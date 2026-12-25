//! A2 / B3 · declarative manifest loader, independent manifest API, version variant selector,
//! extension validator (`targets.x.<agent>` / `mcp.x.<agent>`) and `DeclarativeAdapter`.
//!
//! `validate` and `load` parse and validate a manifest TOML according to adapter API 1
//! (`ADAPTER_API`). Unknown keys, unknown transforms or forbidden extension fields are rejected,
//! never ignored. No file, network or process access anywhere in this module.
//!
//! See `docs/m1-interfaces.md` §11 for the full manifest schema and B4/B5/B6 authoring guide.
pub mod extension;
mod scan;
mod schema;
pub mod version;

pub use schema::Siblings;

use crate::{
    v2::{
        adapter::transforms::{
            self, marked,
            mcp::{find_secret_handles, McpCodec},
            structured,
        },
        contract::{
            error::Code, is_id, redact, sha256_hex, Adapter, AdapterInfo, Budget, Capabilities,
            Capability, Column, Degradation, Effect, EffectKind, Effects, EntryKind, FieldRule,
            FileOp, FragmentSource, HostEnv, ImportClass, ImportContent, ImportItem, ImportSet,
            Instance, InstanceScope, Layer, LoadMode, NodeKind, OwnedRegion, OwnedState, PathScope,
            Plan, PlanOp, ReadOnlyView, Receipt, ResolvedTarget, Resource, SkillInstall,
            SkipReason, Skipped, SourceRef, StructFormat, Support,
        },
        effects::{note_effects, skill_text_effects},
    },
    Result,
};
use extension::ExtensionSchema;
use schema::{OnDemandMode, TextTransform, VariantBody};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};
use version::Version;

/// Adapter manifest API version implemented by this build.
pub const ADAPTER_API: u32 = schema::API;

/// Output of the independent manifest API validator (`manifest::validate`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ManifestSummary {
    pub info: AdapterInfo,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supported_versions: Option<String>,
    pub variants: usize,
    /// Default configuration root, relative to the user home.
    pub home: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub siblings: Option<Siblings>,
    pub target_extensions: ExtensionSchema,
    pub mcp_extensions: ExtensionSchema,
}

/// Independent manifest API: validate a manifest TOML body without instantiating a host.
pub fn validate(text: &str) -> Result<ManifestSummary> {
    let spec = schema::parse(text)?;
    Ok(ManifestSummary {
        info: spec.info,
        supported_versions: spec.supported_versions.map(|v| v.as_str().to_string()),
        variants: spec.variants.len(),
        home: spec.default_home,
        siblings: spec.siblings,
        target_extensions: spec.target_x,
        mcp_extensions: spec.mcp_x,
    })
}

/// Validate a `targets.x.<agent>` map against a raw manifest TOML text using the independent
/// manifest API.
pub fn validate_target_extension(
    manifest_text: &str,
    raw: &Map<String, Value>,
) -> Result<Map<String, Value>> {
    let spec = schema::parse(manifest_text)?;
    spec.target_x.validate_target(raw)
}

/// Validate an `mcp.x.<agent>` map against a raw manifest TOML text using the independent
/// manifest API.
pub fn validate_mcp_extension(
    manifest_text: &str,
    raw: &Map<String, Value>,
) -> Result<Map<String, Value>> {
    let spec = schema::parse(manifest_text)?;
    spec.mcp_x.validate_mcp(raw)
}

/// An adapter defined entirely by a validated manifest.
#[derive(Debug, Clone)]
pub struct DeclarativeAdapter {
    info: AdapterInfo,
    spec: schema::Spec,
    /// Optional user home supplied by the host for expanding `~/` manifest paths (e.g.
    /// `~/.agents/skills`, `~/.claude.json`). When absent, inferred from `instance.home` and
    /// `detect.home` depth.
    user_home: Option<PathBuf>,
}

/// Parse and validate a manifest and return a `DeclarativeAdapter`.
pub fn load(text: &str) -> Result<DeclarativeAdapter> {
    let spec = schema::parse(text)?;
    Ok(DeclarativeAdapter {
        info: spec.info.clone(),
        spec,
        user_home: None,
    })
}

/// Boundary line written before each note inside a managed block so reclaim can tell notes apart.
fn note_marker(id: &str) -> String {
    format!("<!-- continuo:note {id} -->")
}

/// The note a boundary line opens.
pub(crate) fn marked_note(line: &str) -> Option<&str> {
    let id = line.trim().strip_prefix("<!-- continuo:note ")?;
    id.strip_suffix("-->").map(str::trim)
}

/// Simple wildcard matcher supporting `*` anywhere in `pattern`.
fn glob_match(pattern: &str, name: &str) -> bool {
    let parts: Vec<&str> = pattern.split('*').collect();
    if parts.len() == 1 {
        return pattern == name;
    }
    let mut rest = name;
    if !parts[0].is_empty() {
        let Some(after) = rest.strip_prefix(parts[0]) else {
            return false;
        };
        rest = after;
    }
    let last = *parts.last().unwrap();
    if !last.is_empty() {
        let Some(before) = rest.strip_suffix(last) else {
            return false;
        };
        rest = before;
    }
    for mid in &parts[1..parts.len() - 1] {
        if mid.is_empty() {
            continue;
        }
        let Some(idx) = rest.find(mid) else {
            return false;
        };
        rest = &rest[idx + mid.len()..];
    }
    true
}

impl DeclarativeAdapter {
    /// Attach the host's user home directory so `~/` paths in the manifest resolve accurately even
    /// when `instance.home` lives under a custom studio directory.
    pub fn with_user_home(mut self, home: PathBuf) -> Self {
        self.user_home = Some(home);
        self
    }

    /// Absolute paths of the files that shadow this instance's instruction file
    /// (`instructions.shadowed_by`). The host checks them before writing (D1, B5).
    pub fn shadowing_files(&self, instance: &Instance) -> Result<Vec<PathBuf>> {
        let (body, _) = self.effective(instance.version.as_deref());
        let profile = instance.native_profile.as_deref();
        let mut out = Vec::new();
        for template in &body.instructions.shadowed_by {
            if let Some((root, rel)) = self.resolve_template(template, &instance.home, profile)? {
                out.push(rel.split('/').fold(root, |p, seg| p.join(seg)));
            }
        }
        Ok(out)
    }

    /// Validate a `targets.x.<agent>` map against this manifest's `[x.target]` schema.
    pub fn validate_target_extension(
        &self,
        raw: &Map<String, Value>,
    ) -> Result<Map<String, Value>> {
        self.spec.target_x.validate_target(raw)
    }

    /// Validate an `mcp.x.<agent>` map against this manifest's `[x.mcp]` schema.
    pub fn validate_mcp_extension(&self, raw: &Map<String, Value>) -> Result<Map<String, Value>> {
        self.spec.mcp_x.validate_mcp(raw)
    }

    pub fn target_extension_schema(&self) -> &ExtensionSchema {
        &self.spec.target_x
    }

    pub fn mcp_extension_schema(&self) -> &ExtensionSchema {
        &self.spec.mcp_x
    }

    /// The versions this manifest is written for, as it says them.
    pub fn supported_versions(&self) -> Option<&str> {
        self.spec.supported_versions.as_ref().map(|v| v.as_str())
    }

    /// True when the version is unknown/unsupported or selects a read-only variant.
    pub fn is_version_read_only(&self, version: Option<&str>) -> bool {
        self.effective(version).1
    }

    /// `version` is written for, and is newer than every one the agent was tried with.
    pub(super) fn is_newer_than_tried(&self, version: &str) -> bool {
        let tried = self.spec.tried_version.as_ref();
        let newer = Version::parse(version)
            .zip(tried)
            .is_some_and(|(v, tried)| v > *tried);
        newer && !self.is_version_read_only(Some(version))
    }

    /// Matching `[[variants]]` constraint string for `version`, if any.
    pub fn selected_variant(&self, version: Option<&str>) -> Option<&str> {
        let ver = version?;
        self.spec
            .variants
            .iter()
            .find(|v| v.version.matches_str(ver))
            .map(|v| v.version.as_str())
    }

    /// Resolve the layout choice before building ResolvedTarget. An explicit unsupported
    /// mode is never silently replaced by the default.
    pub fn skill_install(
        &self,
        version: Option<&str>,
        requested: Option<SkillInstall>,
    ) -> Result<SkillInstall> {
        let skills = self
            .effective(version)
            .0
            .skills
            .ok_or_else(|| Code::Blocked.err("this adapter does not install skills"))?;
        requested
            .or_else(|| skills.install_modes.first().copied())
            .filter(|mode| skills.install_modes.contains(mode))
            .ok_or_else(|| Code::Blocked.err("unsupported skill install mode"))
    }

    /// Where the skills of `instance` are below its configuration root, when that is where this
    /// adapter puts them: not in a directory of the whole machine, nor in one of a profile.
    pub(super) fn skills_below(&self, instance: &Instance) -> Result<Option<String>> {
        let (body, _) = self.effective(instance.version.as_deref());
        let Some(skills) = body.skills.filter(|_| instance.native_profile.is_none()) else {
            return Ok(None);
        };
        let at = self.resolve_template(&skills.writes[0], &instance.home, None)?;
        Ok(at.and_then(|(root, rel)| (root == instance.home).then_some(rel)))
    }

    /// The default configuration root below HOME, and how the others are told.
    pub(super) fn roots(&self) -> (&str, Option<&Siblings>) {
        (&self.spec.default_home, self.spec.siblings.as_ref())
    }

    /// The instructions file, relative to the configuration root of an agent without profiles.
    pub(super) fn instructions_file(&self) -> &str {
        &self.spec.base.instructions.file
    }

    /// Active MCP codec for `version`, if `[mcp]` is declared.
    pub fn mcp_codec(&self, version: Option<&str>) -> Option<McpCodec> {
        self.effective(version).0.mcp.map(|m| m.codec)
    }

    /// Roots `detect` looks at for `host`: `host.roots`, or the manifest default under
    /// `host.home`.
    pub fn detect_roots(&self, host: &HostEnv) -> Result<Vec<PathBuf>> {
        let roots = if host.roots.is_empty() {
            if !host.home.is_absolute() {
                return Err(Code::OutOfScope.err("the home directory must be an absolute path"));
            }
            vec![host.home.join(&self.spec.default_home)]
        } else {
            host.roots.clone()
        };
        if roots.iter().any(|r| !r.is_absolute()) {
            return Err(Code::OutOfScope.err("configuration roots must be absolute paths"));
        }
        Ok(roots)
    }

    /// Resolve effective variant body and whether this version is forced read-only.
    fn effective(&self, version: Option<&str>) -> (VariantBody, bool) {
        let mut read_only = false;
        if let Some(req) = &self.spec.supported_versions {
            match version {
                Some(v) => {
                    if !req.matches_str(v) {
                        read_only = true;
                    }
                }
                None if self.spec.require_version => {
                    read_only = true;
                }
                None => {}
            }
        }
        let mut body = self.spec.base.clone();
        if let Some(v) = version {
            if let Some(matched) = self
                .spec
                .variants
                .iter()
                .find(|var| var.version.matches_str(v))
            {
                if matched.read_only {
                    read_only = true;
                }
                if let Some(ins) = &matched.instructions {
                    body.instructions = ins.clone();
                }
                if let Some(p) = &matched.persona {
                    body.persona = Some(p.clone());
                }
                if let Some(od) = &matched.on_demand {
                    body.on_demand = Some(od.clone());
                }
                if let Some(sk) = &matched.skills {
                    body.skills = Some(sk.clone());
                }
                if let Some(mcp) = &matched.mcp {
                    body.mcp = Some(mcp.clone());
                }
            }
        }
        (body, read_only)
    }

    fn check_instance(&self, instance: &Instance) -> Result<()> {
        if instance.agent != self.info.id {
            return Err(Code::InvalidParams.err(format!(
                "instance belongs to {}, not {}",
                instance.agent, self.info.id
            )));
        }
        if !instance.home.is_absolute() {
            return Err(Code::OutOfScope.err("the configuration root must be an absolute path"));
        }
        if let Some(p) = &instance.native_profile {
            if !is_id(p) {
                return Err(Code::InvalidParams.err("native_profile must be a format-1 ID"));
            }
        }
        Ok(())
    }

    /// Infer user home for `~/` templates: prefer `self.user_home`, otherwise pop `detect.home`
    /// depth components from `instance.home`.
    fn resolve_user_home(&self, instance_home: &Path) -> Option<PathBuf> {
        if let Some(h) = &self.user_home {
            return Some(h.clone());
        }
        let depth = self.spec.default_home.split('/').count();
        let mut cur = instance_home;
        for _ in 0..depth {
            cur = cur.parent()?;
        }
        Some(cur.to_path_buf())
    }

    /// True when `instance.home` is the default `<user_home>/<detect.home>`.
    fn is_default_root(&self, instance_home: &Path) -> bool {
        self.resolve_user_home(instance_home)
            .is_some_and(|h| h.join(&self.spec.default_home) == instance_home)
    }

    /// Resolve a manifest path template into `(trusted_root, relative_path_under_root)`.
    /// Returns `Ok(None)` when the template needs `{native_profile}` and `native_profile` is
    /// absent.
    fn resolve_template(
        &self,
        template: &str,
        instance_home: &Path,
        native_profile: Option<&str>,
    ) -> Result<Option<(PathBuf, String)>> {
        if template.contains("{native_profile}") && native_profile.is_none() {
            return Ok(None);
        }
        let sub_profile = |s: &str| match native_profile {
            Some(p) => s.replace("{native_profile}", p),
            None => s.to_string(),
        };

        if let Some(rest) = template.strip_prefix("~/") {
            let user_home = self.resolve_user_home(instance_home).ok_or_else(|| {
                Code::OutOfScope.err("cannot resolve user home for manifest ~/ path")
            })?;
            return Ok(Some((user_home, sub_profile(rest))));
        }

        if let Some(rest) = template.strip_prefix("{home}/") {
            return Ok(Some((instance_home.to_path_buf(), sub_profile(rest))));
        }

        if let Some(rest) = template.strip_prefix("{profile_root}/") {
            let rel = match (&self.spec.profile_dir_template, native_profile) {
                (Some(dir_tpl), Some(p)) => {
                    let prefix = dir_tpl.replace("{native_profile}", p);
                    format!("{prefix}/{}", sub_profile(rest))
                }
                _ => sub_profile(rest),
            };
            return Ok(Some((instance_home.to_path_buf(), rel)));
        }

        Ok(Some((instance_home.to_path_buf(), sub_profile(template))))
    }

    fn join_rel(root: &Path, rel: &str) -> PathBuf {
        rel.split('/')
            .fold(root.to_path_buf(), |p, part| p.join(part))
    }

    fn mcp_template<'a>(&self, mcp: &'a schema::Mcp, instance_home: &Path) -> &'a str {
        if let Some(dr) = &mcp.default_root_file {
            if self.is_default_root(instance_home) {
                return dr.as_str();
            }
        }
        mcp.file.as_str()
    }

    fn skip(set: &mut ImportSet, path: &Path, reason: SkipReason, detail: &str) {
        set.skipped.push(Skipped {
            path: path.to_path_buf(),
            reason,
            detail: detail.into(),
        });
    }

    fn effects_of(detectors: &[scan::Detector], text: &str, path: &Path, entry: &str) -> Effects {
        let mut effects = note_effects(entry, None, Some(text));
        let does = |e: &Effect| detectors.iter().any(|d| d.kind() == e.kind);
        effects.0.retain(does);
        for effect in &mut effects.0 {
            effect.path = Some(path.display().to_string());
        }
        effects
    }

    /// Add `(root, rel, is_tree)` entries into a root-grouped `Vec<PathScope>`.
    fn collect_scopes(
        &self,
        instance: &Instance,
        entries: Vec<(PathBuf, String, bool)>,
    ) -> Result<Vec<PathScope>> {
        let mut by_root: BTreeMap<PathBuf, PathScope> = BTreeMap::new();
        for (root, rel, is_tree) in entries {
            let scope = by_root.entry(root.clone()).or_insert_with(|| {
                let mut s = PathScope::new(&root);
                if root == instance.home || Some(&root) == instance.skills_home.as_ref() {
                    for ex in &self.spec.exclude {
                        s = s.exclude(ex);
                        if let (Some(template), Some(profile)) =
                            (&self.spec.profile_dir_template, &instance.native_profile)
                        {
                            let prefix = template.replace("{native_profile}", profile);
                            s = s.exclude(format!("{prefix}/{ex}"));
                        }
                    }
                }
                s
            });
            if is_tree {
                if !scope.trees.contains(&rel) {
                    scope.trees.push(rel);
                }
            } else if !scope.files.contains(&rel) {
                scope.files.push(rel);
            }
        }
        let scopes: Vec<PathScope> = by_root.into_values().collect();
        for s in &scopes {
            s.validate()?;
        }
        Ok(scopes)
    }

    /// Build `FieldRule`s for every structured file declared by the effective manifest.
    fn field_rules(&self, instance: &Instance, body: &VariantBody) -> Result<Vec<FieldRule>> {
        let mut rules = Vec::new();
        if let TextTransform::TomlStringKey { pointer } = &body.instructions.transform {
            if let Some((root, rel)) = self.resolve_template(
                &body.instructions.file,
                &instance.home,
                instance.native_profile.as_deref(),
            )? {
                rules.push(FieldRule {
                    path: Self::join_rel(&root, &rel),
                    format: StructFormat::Toml,
                    portable: vec![pointer.clone()],
                    secret: Vec::new(),
                });
            }
        }
        if let Some(persona) = &body.persona {
            if let TextTransform::TomlStringKey { pointer } = &persona.transform {
                if let Some((root, rel)) = self.resolve_template(
                    &persona.file,
                    &instance.home,
                    instance.native_profile.as_deref(),
                )? {
                    rules.push(FieldRule {
                        path: Self::join_rel(&root, &rel),
                        format: StructFormat::Toml,
                        portable: vec![pointer.clone()],
                        secret: Vec::new(),
                    });
                }
            }
        }
        if let Some(mcp) = &body.mcp {
            let tpl = self.mcp_template(mcp, &instance.home);
            if let Some((root, rel)) =
                self.resolve_template(tpl, &instance.home, instance.native_profile.as_deref())?
            {
                let table = &mcp.codec.table;
                let mut portable = Vec::new();
                for k in mcp.codec.managed_keys() {
                    portable.push(format!("/{table}/*/{k}"));
                }
                for k in self.spec.mcp_x.field_names() {
                    portable.push(format!("/{table}/*/{k}"));
                }
                let mut secret = vec![
                    format!("/{table}/*/{}", mcp.codec.http.url),
                    format!("/{table}/*/{}", mcp.codec.stdio.args),
                ];
                if let Some(h) = &mcp.codec.http.headers {
                    secret.push(format!("/{table}/*/{h}/*"));
                }
                if let Some(e) = &mcp.codec.stdio.env {
                    secret.push(format!("/{table}/*/{e}/*"));
                }
                rules.push(FieldRule {
                    path: Self::join_rel(&root, &rel),
                    format: mcp.codec.format,
                    portable,
                    secret,
                });
            }
        }
        Ok(rules)
    }

    /// Physical/logical resource paths this instance reads (used by `planner` to identify shared
    /// readers of skills and MCP configs).
    pub fn read_resources(&self, instance: &Instance) -> Result<Vec<PathBuf>> {
        self.check_instance(instance)?;
        let (body, _) = self.effective(instance.version.as_deref());
        let mut out = Vec::new();
        if let Some((r, rel)) = self.resolve_template(
            &body.instructions.file,
            &instance.home,
            instance.native_profile.as_deref(),
        )? {
            out.push(Self::join_rel(&r, &rel));
        }
        if let Some(p) = &body.persona {
            if let Some((r, rel)) =
                self.resolve_template(&p.file, &instance.home, instance.native_profile.as_deref())?
            {
                out.push(Self::join_rel(&r, &rel));
            }
        }
        if let Some(sk) = &body.skills {
            for rd in &sk.reads {
                if let Some((r, rel)) = self.resolve_template(
                    rd,
                    instance.skills_root(),
                    instance.native_profile.as_deref(),
                )? {
                    out.push(Self::join_rel(&r, &rel));
                }
            }
        }
        if let Some(mcp) = &body.mcp {
            let tpl = self.mcp_template(mcp, &instance.home);
            if let Some((r, rel)) =
                self.resolve_template(tpl, &instance.home, instance.native_profile.as_deref())?
            {
                out.push(Self::join_rel(&r, &rel));
            }
        }
        out.sort();
        out.dedup();
        Ok(out)
    }
}

impl Adapter for DeclarativeAdapter {
    fn info(&self) -> &AdapterInfo {
        &self.info
    }

    fn detect_scope(&self, host: &HostEnv) -> Result<Vec<PathScope>> {
        let mut scopes = Vec::new();
        for root in self.detect_roots(host)? {
            let mut scope = PathScope::new(&root);
            for ex in &self.spec.exclude {
                scope = scope.exclude(ex);
            }
            if let Some((r, rel)) =
                self.resolve_template(&self.spec.base.instructions.file, &root, None)?
            {
                if r == root {
                    scope = scope.file(rel);
                }
            }
            if let Some(pd) = &self.spec.profiles_dir {
                // List the profile directory and stat its immediate entries only.
                // No profile contents belong in the detection view.
                scope = scope.file(pd);
            }
            if self.spec.profile_file_suffix.is_some() {
                scope = scope.tree("");
            }
            scope.validate()?;
            scopes.push(scope);
        }
        Ok(scopes)
    }

    fn scope(&self, instance: &Instance) -> Result<InstanceScope> {
        self.check_instance(instance)?;
        let (body, version_ro) = self.effective(instance.version.as_deref());
        let read_only = instance.read_only || version_ro;
        let profile = instance.native_profile.as_deref();

        let mut read_entries = Vec::new();
        let mut write_entries = Vec::new();

        if let Some((r, rel)) =
            self.resolve_template(&body.instructions.file, &instance.home, profile)?
        {
            read_entries.push((r.clone(), rel.clone(), false));
            write_entries.push((r, rel, false));
        }
        if let Some(persona) = &body.persona {
            if let Some((r, rel)) = self.resolve_template(&persona.file, &instance.home, profile)? {
                read_entries.push((r.clone(), rel.clone(), false));
                write_entries.push((r, rel, false));
            }
        }
        if let Some(skills) = &body.skills {
            for rd in &skills.reads {
                if let Some((r, rel)) =
                    self.resolve_template(rd, instance.skills_root(), profile)?
                {
                    read_entries.push((r, rel, true));
                }
            }
            for wr in &skills.writes {
                if let Some((r, rel)) =
                    self.resolve_template(wr, instance.skills_root(), profile)?
                {
                    read_entries.push((r.clone(), rel.clone(), true));
                    write_entries.push((r, rel, true));
                }
            }
        }
        if let Some(mcp) = &body.mcp {
            let tpl = self.mcp_template(mcp, &instance.home);
            if let Some((r, rel)) = self.resolve_template(tpl, &instance.home, profile)? {
                read_entries.push((r.clone(), rel.clone(), false));
                write_entries.push((r, rel, false));
            }
        }

        let read = self.collect_scopes(instance, read_entries)?;
        let write = if read_only {
            Vec::new()
        } else {
            self.collect_scopes(instance, write_entries)?
        };
        let fields = self.field_rules(instance, &body)?;
        Ok(InstanceScope {
            read,
            write,
            fields,
        })
    }

    fn detect(&self, host: &HostEnv, view: &dyn ReadOnlyView) -> Result<Vec<Instance>> {
        let mut found: Vec<Instance> = Vec::new();
        for root in self.detect_roots(host)? {
            let is_dir = matches!(view.stat(&root)?, Some(s) if s.kind == NodeKind::Dir);
            let ins_exists =
                match self.resolve_template(&self.spec.base.instructions.file, &root, None)? {
                    Some((r, rel)) => view.stat(&Self::join_rel(&r, &rel))?.is_some(),
                    None => false,
                };
            if (is_dir || ins_exists)
                && !found
                    .iter()
                    .any(|i| i.home == root && i.native_profile.is_none())
            {
                found.push(Instance {
                    agent: self.info.id.clone(),
                    home: root.clone(),
                    native_profile: None,
                    version: None,
                    read_only: false,
                    skills_home: None,
                    skills_with: Vec::new(),
                });
            }
            if let Some(pd) = &self.spec.profiles_dir {
                let profiles_path = Self::join_rel(&root, pd);
                if matches!(view.stat(&profiles_path)?, Some(s) if s.kind == NodeKind::Dir) {
                    for name in view.list(&profiles_path)? {
                        if is_id(&name)
                            && matches!(
                                view.stat(&profiles_path.join(&name))?,
                                Some(s) if s.kind == NodeKind::Dir
                            )
                        {
                            found.push(Instance {
                                agent: self.info.id.clone(),
                                home: root.clone(),
                                native_profile: Some(name),
                                version: None,
                                read_only: false,
                                skills_home: None,
                                skills_with: Vec::new(),
                            });
                        }
                    }
                }
            }
            if let Some(suffix) = &self.spec.profile_file_suffix {
                if is_dir {
                    for name in view.list(&root)? {
                        if let Some(profile) = name.strip_suffix(suffix.as_str()) {
                            if is_id(profile) {
                                found.push(Instance {
                                    agent: self.info.id.clone(),
                                    home: root.clone(),
                                    native_profile: Some(profile.to_string()),
                                    version: None,
                                    read_only: false,
                                    skills_home: None,
                                    skills_with: Vec::new(),
                                });
                            }
                        }
                    }
                }
            }
        }
        Ok(found)
    }

    fn capabilities(&self, instance: &Instance) -> Capabilities {
        let (body, version_ro) = self.effective(instance.version.as_deref());
        let writable = !instance.read_only && !version_ro;
        let mut caps = vec![Capability {
            scope: body.instructions.scope.clone(),
            resource: Resource::Instructions,
            read: true,
            write: writable,
            reclaim: true,
        }];
        if let Some(p) = &body.persona {
            caps.push(Capability {
                scope: p.scope.clone(),
                resource: Resource::Persona,
                read: true,
                write: writable,
                reclaim: true,
            });
        }
        if let Some(s) = &body.skills {
            caps.push(Capability {
                scope: s.scope.clone(),
                resource: Resource::Skills,
                read: true,
                write: writable,
                reclaim: true,
            });
        }
        if let Some(m) = &body.mcp {
            caps.push(Capability {
                scope: m.scope.clone(),
                resource: Resource::Mcp,
                read: true,
                write: writable,
                reclaim: true,
            });
        }
        Capabilities(caps)
    }

    fn import(&self, instance: &Instance, view: &dyn ReadOnlyView) -> Result<ImportSet> {
        self.check_instance(instance)?;
        let (body, _) = self.effective(instance.version.as_deref());
        let profile = instance.native_profile.as_deref();
        let mut set = ImportSet {
            agent: self.info.id.clone(),
            home: instance.home.clone(),
            items: Vec::new(),
            skipped: Vec::new(),
        };

        // 1. Resident instructions
        if let Some((root, rel)) =
            self.resolve_template(&body.instructions.file, &instance.home, profile)?
        {
            let path = Self::join_rel(&root, &rel);
            import_text_resource(
                &path,
                &body.instructions.transform,
                &body.instructions.import_id,
                &body.instructions.managed_id,
                &body.instructions.detectors,
                Column::Common,
                view,
                &mut set,
            )?;
        }

        // 2. Persona instructions (if declared and resolvable for this instance)
        if let Some(persona) = &body.persona {
            if let Some((root, rel)) =
                self.resolve_template(&persona.file, &instance.home, profile)?
            {
                let path = Self::join_rel(&root, &rel);
                let col = match profile {
                    Some(p) => Column::Persona { set: p.to_string() },
                    None => Column::Common,
                };
                import_text_resource(
                    &path,
                    &persona.transform,
                    &persona.import_id,
                    &persona.managed_id,
                    &persona.detectors,
                    col,
                    view,
                    &mut set,
                )?;
            }
        }

        // 3. Skills
        if let Some(skills) = &body.skills {
            let mut seen_dirs: BTreeSet<PathBuf> = BTreeSet::new();
            for rd in &skills.reads {
                let Some((root, rel)) =
                    self.resolve_template(rd, instance.skills_root(), profile)?
                else {
                    continue;
                };
                let dir = Self::join_rel(&root, &rel);
                if !seen_dirs.insert(dir.clone()) {
                    continue;
                }
                import_skills_dir(&dir, skills, view, &mut set)?;
            }
        }

        // 4. MCP servers (from the host-filtered view — adapter never sees raw secrets!)
        if let Some(mcp) = &body.mcp {
            let tpl = self.mcp_template(mcp, &instance.home);
            if let Some((root, rel)) = self.resolve_template(tpl, &instance.home, profile)? {
                let path = Self::join_rel(&root, &rel);
                import_mcp_file(
                    &path,
                    &mcp.codec,
                    &self.spec.mcp_x.field_names(),
                    view,
                    &mut set,
                )?;
            }
        }

        Ok(set)
    }

    fn render(&self, instance: &Instance, target: &ResolvedTarget) -> Result<Plan> {
        self.check_instance(instance)?;
        if target.agent != self.info.id {
            return Err(Code::InvalidParams.err(format!(
                "target {} is for {}, not {}",
                target.id, target.agent, self.info.id
            )));
        }
        if target.home != instance.home {
            return Err(Code::InvalidParams.err("target and instance have different roots"));
        }
        // Validate target.extension (`targets.x.<agent>`) against this manifest's schema.
        let _validated_ext = self.spec.target_x.validate_target(&target.extension)?;

        let (body, version_ro) = self.effective(instance.version.as_deref());
        let read_only = instance.read_only || version_ro;
        let profile = target
            .native_profile
            .as_deref()
            .or(instance.native_profile.as_deref());

        let mut degradations = Vec::new();
        let mut effects = Effects::none();
        let mut ops: Vec<PlanOp> = Vec::new();
        let manual_steps: Vec<String> = Vec::new();
        let mut resident_chars: u64 = 0;
        let mut index_chars: u64 = 0;

        if read_only {
            let reason = if version_ro {
                "unknown or unsupported agent version; adapter is read-only"
            } else {
                "the instance is read-only (unknown version or missing capability)"
            };
            push_block(&mut degradations, &target.id, reason);
            if version_ro {
                effects.push(EffectKind::Unknown, None, reason);
            }
        }

        let supports_persona = body.instructions.include_persona || body.persona.is_some();
        let supports_profiles = self.spec.profile_dir_template.is_some()
            || body
                .persona
                .as_ref()
                .is_some_and(|p| p.file.contains("{native_profile}"));
        if (target.persona.is_some() && !supports_persona)
            || (target.native_profile.is_some() && !supports_profiles)
        {
            push_block(
                &mut degradations,
                &target.id,
                "personas and native profiles are not declared by this manifest",
            );
        }

        // Partition on-demand notes between skill-rendered and index-rendered.
        let mut common_indexes: Vec<&crate::v2::contract::ResolvedOnDemand> = Vec::new();
        let mut persona_indexes: Vec<&crate::v2::contract::ResolvedOnDemand> = Vec::new();
        let mut skill_on_demand: Vec<&crate::v2::contract::ResolvedOnDemand> = Vec::new();

        for od in &target.on_demand {
            let Some(cfg) = &body.on_demand else {
                push_block(
                    &mut degradations,
                    &od.id,
                    "on-demand notes are not declared by this manifest",
                );
                continue;
            };
            let mode = match od.layer {
                Layer::Common => cfg.common_mode,
                Layer::Persona | Layer::Project => cfg.persona_mode,
            };
            match mode {
                OnDemandMode::Skill => {
                    if body.skills.is_some() {
                        skill_on_demand.push(od);
                    } else {
                        // Degrade to index when skills aren't declared.
                        degradations.push(Degradation {
                            item: od.id.clone(),
                            support: Support::Simulated,
                            reason: "no native skills directory; rendered as resident index line"
                                .into(),
                        });
                        if od.layer == Layer::Common {
                            common_indexes.push(od);
                        } else {
                            persona_indexes.push(od);
                        }
                    }
                }
                OnDemandMode::Index => {
                    if od.layer == Layer::Common {
                        common_indexes.push(od);
                    } else {
                        persona_indexes.push(od);
                    }
                }
            }
        }

        // 1. Resident instructions
        if let Some((root, rel)) =
            self.resolve_template(&body.instructions.file, &instance.home, profile)?
        {
            let ins_path = Self::join_rel(&root, &rel);
            let ins_notes: Vec<_> = target
                .always
                .iter()
                .filter(|n| {
                    if body.instructions.include_persona {
                        true
                    } else if body.persona.is_some() || body.instructions.scope == "shared" {
                        n.layer == Layer::Common
                    } else {
                        true
                    }
                })
                .collect();

            let mut ins_indexes: Vec<&crate::v2::contract::ResolvedOnDemand> =
                common_indexes.clone();
            if body.instructions.include_persona && body.persona.is_none() {
                ins_indexes.extend(persona_indexes.iter().copied());
            }

            let (rendered_body, sources, idx_len) = build_note_block(
                &ins_notes,
                &ins_indexes,
                &body.instructions.detectors,
                &ins_path,
                &mut effects,
                &mut degradations,
                body.instructions.transform == TextTransform::MarkedBlock,
            );
            resident_chars += rendered_body.chars().count() as u64;
            index_chars += idx_len;

            let op = match &body.instructions.transform {
                TextTransform::MarkedBlock => FileOp::MarkedBlock {
                    path: ins_path,
                    start: marked::START.to_string(),
                    end: marked::END.to_string(),
                    body: (!ins_notes.is_empty() || !ins_indexes.is_empty())
                        .then_some(rendered_body),
                },
                TextTransform::TomlStringKey { pointer } => FileOp::StructKey {
                    path: ins_path,
                    format: StructFormat::Toml,
                    pointer: pointer.clone(),
                    value: (!ins_notes.is_empty() || !ins_indexes.is_empty())
                        .then_some(Value::String(rendered_body)),
                },
            };
            ops.push(PlanOp::new(op, sources));
        }

        // 2. Separate persona instructions (e.g. Codex `<profile>.config.toml`)
        if let Some(persona) = &body.persona {
            let persona_notes: Vec<_> = target
                .always
                .iter()
                .filter(|n| n.layer != Layer::Common)
                .collect();
            let has_persona_content = !persona_notes.is_empty() || !persona_indexes.is_empty();
            if has_persona_content || target.persona.is_some() || target.native_profile.is_some() {
                match self.resolve_template(&persona.file, &instance.home, profile)? {
                    Some((root, rel)) => {
                        let p_path = Self::join_rel(&root, &rel);
                        let (rendered_body, sources, idx_len) = build_note_block(
                            &persona_notes,
                            &persona_indexes,
                            &persona.detectors,
                            &p_path,
                            &mut effects,
                            &mut degradations,
                            persona.transform == TextTransform::MarkedBlock,
                        );
                        resident_chars += rendered_body.chars().count() as u64;
                        index_chars += idx_len;
                        let op = match &persona.transform {
                            TextTransform::MarkedBlock => FileOp::MarkedBlock {
                                path: p_path,
                                start: marked::START.to_string(),
                                end: marked::END.to_string(),
                                body: has_persona_content.then_some(rendered_body),
                            },
                            TextTransform::TomlStringKey { pointer } => FileOp::StructKey {
                                path: p_path,
                                format: StructFormat::Toml,
                                pointer: pointer.clone(),
                                value: has_persona_content.then_some(Value::String(rendered_body)),
                            },
                        };
                        ops.push(PlanOp::new(op, sources));
                    }
                    None => {
                        push_block(
                            &mut degradations,
                            &target.id,
                            "persona instructions require a native_profile; refused to write persona into global instructions",
                        );
                    }
                }
            }
        }

        // 3. Skills + on-demand rendered as skills
        if !target.skills.is_empty() || !skill_on_demand.is_empty() {
            let Some(skills_cfg) = &body.skills else {
                for skill in &target.skills {
                    push_block(
                        &mut degradations,
                        &skill.id,
                        "skills are not declared by this manifest",
                    );
                }
                for od in &skill_on_demand {
                    push_block(
                        &mut degradations,
                        &od.id,
                        "skills are not declared by this manifest",
                    );
                }
                // Continue collecting remaining degradations.
                return finish_plan(
                    target,
                    &self.info.id,
                    &body,
                    &self.spec.mcp_x,
                    instance,
                    profile,
                    ops,
                    effects,
                    degradations,
                    resident_chars,
                    index_chars,
                    manual_steps,
                    |mcp, p| self.mcp_template(mcp, p),
                    |t, h, p| self.resolve_template(t, h, p),
                );
            };
            let write_tpl = &skills_cfg.writes[0];
            let Some((sk_root, sk_rel)) =
                self.resolve_template(write_tpl, instance.skills_root(), profile)?
            else {
                push_block(
                    &mut degradations,
                    &target.id,
                    "skills write directory requires a native_profile",
                );
                return finish_plan(
                    target,
                    &self.info.id,
                    &body,
                    &self.spec.mcp_x,
                    instance,
                    profile,
                    ops,
                    effects,
                    degradations,
                    resident_chars,
                    index_chars,
                    manual_steps,
                    |mcp, p| self.mcp_template(mcp, p),
                    |t, h, p| self.resolve_template(t, h, p),
                );
            };
            let skills_dir = Self::join_rel(&sk_root, &sk_rel);
            let skills_shared = skills_cfg.scope == "shared" || !instance.skills_with.is_empty();

            for od in &skill_on_demand {
                let dest = skills_dir.join(&od.id).join("SKILL.md");
                let content = render_on_demand_skill(od);
                effects.extend(Self::effects_of(
                    &body.instructions.detectors,
                    &od.body,
                    &dest,
                    &od.id,
                ));
                if skills_shared && od.layer != Layer::Common {
                    effects.0.push(Effect {
                        kind: EffectKind::VisibilityExpansion,
                        path: Some(dest.display().to_string()),
                        entry: Some(od.id.clone()),
                        detail: format!(
                            "按需文字「{}」只给一个人格用，却要放进大家共用的技能目录",
                            od.id
                        ),
                    });
                }
                index_chars += od.when.chars().count() as u64;
                ops.push(PlanOp::new(
                    FileOp::WholeFile {
                        path: dest,
                        content: content.into_bytes(),
                        executable: false,
                        private: false,
                    },
                    vec![FragmentSource {
                        kind: EntryKind::Note,
                        id: od.id.clone(),
                        layer: od.layer,
                        sha256: od.sha256.clone(),
                    }],
                ));
            }

            for skill in &target.skills {
                if !skills_cfg.install_modes.contains(&skill.install) {
                    push_block(
                        &mut degradations,
                        &skill.id,
                        "requested skill install mode is not supported by this manifest",
                    );
                    continue;
                }
                let dest = skills_dir.join(&skill.id);
                // Report effects from `SkillFile` metadata without reading bytes.
                for file in &skill.files {
                    let fpath = dest.join(&file.path).display().to_string();
                    if file.executable {
                        effects.0.push(Effect {
                            kind: EffectKind::ExecutableBit,
                            path: Some(fpath.clone()),
                            entry: Some(skill.id.clone()),
                            detail: format!("技能「{}」里的 {} 带可执行标记", skill.id, file.path),
                        });
                    }
                    if file.executable || scan::is_script_path(&file.path) {
                        effects.0.push(Effect {
                            kind: EffectKind::ExecutableContent,
                            path: Some(fpath),
                            entry: Some(skill.id.clone()),
                            detail: format!("技能「{}」里有脚本或程序 {}", skill.id, file.path),
                        });
                    }
                }
                if skills_shared && skill.layer != Layer::Common {
                    effects.0.push(Effect {
                        kind: EffectKind::VisibilityExpansion,
                        path: Some(dest.display().to_string()),
                        entry: Some(skill.id.clone()),
                        detail: format!(
                            "技能「{}」只给一个人格用，却要放进大家共用的技能目录",
                            skill.id
                        ),
                    });
                }
                let source_rec = vec![FragmentSource {
                    kind: EntryKind::Skill,
                    id: skill.id.clone(),
                    layer: skill.layer,
                    sha256: skill.sha256.clone(),
                }];
                let op = match skill.install {
                    crate::v2::contract::SkillInstall::Symlink => FileOp::Symlink {
                        path: dest,
                        target: skill.source.clone(),
                    },
                    // Copy installs are expanded from `skill.source` by the planner (`B3`),
                    // verifying every file's SHA-256 against `skill.files`.
                    crate::v2::contract::SkillInstall::Copy => FileOp::Dir { path: dest },
                };
                ops.push(PlanOp::new(op, source_rec));
            }
        }

        // 4. MCP servers
        finish_plan(
            target,
            &self.info.id,
            &body,
            &self.spec.mcp_x,
            instance,
            profile,
            ops,
            effects,
            degradations,
            resident_chars,
            index_chars,
            manual_steps,
            |mcp, p| self.mcp_template(mcp, p),
            |t, h, p| self.resolve_template(t, h, p),
        )
    }

    fn read_owned(
        &self,
        instance: &Instance,
        view: &dyn ReadOnlyView,
        receipt: &Receipt,
    ) -> Result<OwnedState> {
        self.check_instance(instance)?;
        let (body, _) = self.effective(instance.version.as_deref());
        let profile = instance.native_profile.as_deref();

        // Map known structured file paths to their formats.
        let mut struct_formats: BTreeMap<PathBuf, StructFormat> = BTreeMap::new();
        let mut owned_paths: BTreeSet<PathBuf> = BTreeSet::new();

        if let Some((r, rel)) =
            self.resolve_template(&body.instructions.file, &instance.home, profile)?
        {
            let p = Self::join_rel(&r, &rel);
            owned_paths.insert(p.clone());
            if matches!(
                body.instructions.transform,
                TextTransform::TomlStringKey { .. }
            ) {
                struct_formats.insert(p, StructFormat::Toml);
            }
        }
        if let Some(persona) = &body.persona {
            if let Some((r, rel)) = self.resolve_template(&persona.file, &instance.home, profile)? {
                let p = Self::join_rel(&r, &rel);
                owned_paths.insert(p.clone());
                if matches!(persona.transform, TextTransform::TomlStringKey { .. }) {
                    struct_formats.insert(p, StructFormat::Toml);
                }
            }
        }
        if let Some(mcp) = &body.mcp {
            let tpl = self.mcp_template(mcp, &instance.home);
            if let Some((r, rel)) = self.resolve_template(tpl, &instance.home, profile)? {
                let p = Self::join_rel(&r, &rel);
                owned_paths.insert(p.clone());
                struct_formats.insert(p, mcp.codec.format);
            }
        }
        let mut skill_dirs: Vec<PathBuf> = Vec::new();
        if let Some(skills) = &body.skills {
            for wr in &skills.writes {
                if let Some((r, rel)) =
                    self.resolve_template(wr, instance.skills_root(), profile)?
                {
                    skill_dirs.push(Self::join_rel(&r, &rel));
                }
            }
        }

        let mut regions = Vec::new();
        let mut file_cache: BTreeMap<PathBuf, Option<String>> = BTreeMap::new();

        for entry in &receipt.entries {
            let in_skills = skill_dirs.iter().any(|d| entry.path.starts_with(d));
            if !owned_paths.contains(&entry.path) && !in_skills {
                continue;
            }
            for fragment in &entry.fragments {
                match fragment.locator.as_deref() {
                    Some(loc) if loc == marked::START => {
                        let text = read_utf8_cached(&mut file_cache, view, &entry.path)?;
                        let current = match text.as_deref() {
                            Some(t) => marked::extract(t, marked::START, marked::END)?,
                            None => None,
                        };
                        regions.push(OwnedRegion {
                            path: entry.path.clone(),
                            locator: fragment.locator.clone(),
                            recorded: fragment.sha256.clone(),
                            current: current.as_deref().map(|b| sha256_hex(b.as_bytes())),
                            text: current.filter(|b| redact::suspect(b.as_bytes()).is_none()),
                        });
                    }
                    Some(ptr) if ptr.starts_with('/') => {
                        let Some(&fmt) = struct_formats.get(&entry.path) else {
                            continue;
                        };
                        let text = read_utf8_cached(&mut file_cache, view, &entry.path)?;
                        let current_val = match text.as_deref() {
                            Some(t) => structured::extract(fmt, t, ptr)?,
                            None => None,
                        };
                        let digest = current_val
                            .as_ref()
                            .map(structured::canonical_digest)
                            .transpose()?;
                        let safe_text = current_val.and_then(|v| {
                            let s = match v {
                                Value::String(s) => s,
                                other => serde_json::to_string(&other).ok()?,
                            };
                            (redact::suspect(s.as_bytes()).is_none()).then_some(s)
                        });
                        regions.push(OwnedRegion {
                            path: entry.path.clone(),
                            locator: fragment.locator.clone(),
                            recorded: fragment.sha256.clone(),
                            current: digest,
                            text: safe_text,
                        });
                    }
                    None if in_skills => {
                        let node = transforms::current_node(view, &entry.path)?;
                        regions.push(OwnedRegion {
                            path: entry.path.clone(),
                            locator: None,
                            recorded: fragment.sha256.clone(),
                            current: node.as_ref().map(|n| n.sha256()),
                            text: None,
                        });
                    }
                    _ => {}
                }
            }
        }
        Ok(OwnedState { regions })
    }
}

fn push_block(degradations: &mut Vec<Degradation>, item: &str, reason: &str) {
    degradations.push(Degradation {
        item: item.to_string(),
        support: Support::Blocked,
        reason: reason.to_string(),
    });
}

fn read_utf8_cached(
    cache: &mut BTreeMap<PathBuf, Option<String>>,
    view: &dyn ReadOnlyView,
    path: &Path,
) -> Result<Option<String>> {
    if let Some(hit) = cache.get(path) {
        return Ok(hit.clone());
    }
    let val = match view.read(path)? {
        None => None,
        Some(bytes) => Some(
            String::from_utf8(bytes)
                .map_err(|_| Code::Blocked.err("the managed file is not UTF-8 text"))?,
        ),
    };
    cache.insert(path.to_path_buf(), val.clone());
    Ok(val)
}

#[allow(clippy::too_many_arguments)]
fn import_text_resource(
    path: &Path,
    transform: &TextTransform,
    import_id: &str,
    managed_id: &str,
    detectors: &[scan::Detector],
    default_column: Column,
    view: &dyn ReadOnlyView,
    set: &mut ImportSet,
) -> Result<()> {
    let stat = match view.stat(path) {
        Ok(Some(stat)) => stat,
        Ok(None) => return Ok(()),
        Err(e) if Code::OutOfScope.is(&e) => {
            DeclarativeAdapter::skip(set, path, SkipReason::OutOfScope, "outside the read scope");
            return Ok(());
        }
        Err(e) => return Err(e),
    };
    if stat.kind == NodeKind::Dir {
        DeclarativeAdapter::skip(set, path, SkipReason::Unsupported, "not a regular file");
        return Ok(());
    }
    let bytes = match read_or_skip(view, path, set)? {
        Some(b) => b,
        None => return Ok(()),
    };
    let Ok(text) = std::str::from_utf8(&bytes) else {
        DeclarativeAdapter::skip(set, path, SkipReason::Unsupported, "not UTF-8 text");
        return Ok(());
    };
    let source = |locator: Option<&str>| SourceRef {
        path: path.to_path_buf(),
        locator: locator.map(str::to_string),
        link: stat.link.clone(),
        sha256: sha256_hex(&bytes),
    };

    match transform {
        TextTransform::MarkedBlock => {
            let managed = marked::extract(text, marked::START, marked::END)?;
            let outside = marked::splice(Some(text), marked::START, marked::END, None)?;
            if !outside.trim().is_empty() {
                let effects = DeclarativeAdapter::effects_of(detectors, &outside, path, import_id);
                let column = column_with_effects(default_column.clone(), &effects);
                set.items.push(ImportItem {
                    kind: EntryKind::Note,
                    id: import_id.to_string(),
                    source: source(None),
                    class: ImportClass::External,
                    load: Some(LoadMode::Always),
                    when: None,
                    column,
                    content: ImportContent::Note { markdown: outside },
                    effects,
                    secrets: Vec::new(),
                    untranslatable: Vec::new(),
                });
            }
            if let Some(body) = managed {
                let effects = DeclarativeAdapter::effects_of(detectors, &body, path, managed_id);
                set.items.push(ImportItem {
                    kind: EntryKind::Note,
                    id: managed_id.to_string(),
                    source: source(Some(marked::START)),
                    class: ImportClass::Managed,
                    load: Some(LoadMode::Always),
                    when: None,
                    column: default_column,
                    content: ImportContent::Note { markdown: body },
                    effects,
                    secrets: Vec::new(),
                    untranslatable: Vec::new(),
                });
            }
        }
        TextTransform::TomlStringKey { pointer } => {
            if let Some(Value::String(s)) = structured::extract(StructFormat::Toml, text, pointer)?
            {
                if !s.trim().is_empty() {
                    let effects = DeclarativeAdapter::effects_of(detectors, &s, path, import_id);
                    let column = column_with_effects(default_column, &effects);
                    set.items.push(ImportItem {
                        kind: EntryKind::Note,
                        id: import_id.to_string(),
                        source: source(Some(pointer)),
                        class: ImportClass::External,
                        load: Some(LoadMode::Always),
                        when: None,
                        column,
                        content: ImportContent::Note { markdown: s },
                        effects,
                        secrets: Vec::new(),
                        untranslatable: Vec::new(),
                    });
                }
            }
        }
    }
    Ok(())
}

fn read_or_skip(
    view: &dyn ReadOnlyView,
    path: &Path,
    set: &mut ImportSet,
) -> Result<Option<Vec<u8>>> {
    match view.read(path) {
        Ok(Some(bytes)) => Ok(Some(bytes)),
        Ok(None) => {
            DeclarativeAdapter::skip(set, path, SkipReason::Unsupported, "dangling symlink");
            Ok(None)
        }
        Err(e) if Code::OutOfScope.is(&e) => {
            DeclarativeAdapter::skip(
                set,
                path,
                SkipReason::OutOfScope,
                "symlink leaves the read scope",
            );
            Ok(None)
        }
        Err(e) if Code::TooLarge.is(&e) => {
            DeclarativeAdapter::skip(set, path, SkipReason::TooLarge, "exceeds the read limit");
            Ok(None)
        }
        Err(e) if Code::InvalidParams.is(&e) => {
            DeclarativeAdapter::skip(set, path, SkipReason::Unsupported, "not a regular file");
            Ok(None)
        }
        Err(e) if Code::Blocked.is(&e) => {
            DeclarativeAdapter::skip(
                set,
                path,
                SkipReason::NotRead,
                "looks like it contains a credential",
            );
            Ok(None)
        }
        Err(e) => Err(e),
    }
}

fn column_with_effects(default_column: Column, effects: &Effects) -> Column {
    if effects.is_empty() {
        default_column
    } else {
        let mut kinds: Vec<String> = Vec::new();
        for e in &effects.0 {
            let kind = serde_json::to_value(e.kind)
                .ok()
                .and_then(|v| v.as_str().map(str::to_string))
                .unwrap_or_default();
            if !kinds.contains(&kind) {
                kinds.push(kind);
            }
        }
        Column::Attention {
            reason: format!("contains {}", kinds.join(", ")),
        }
    }
}

fn import_skills_dir(
    dir: &Path,
    skills: &schema::Skills,
    view: &dyn ReadOnlyView,
    set: &mut ImportSet,
) -> Result<()> {
    let Ok(Some(st)) = view.stat(dir) else {
        return Ok(());
    };
    if st.kind != NodeKind::Dir && st.kind != NodeKind::Symlink {
        return Ok(());
    }
    let bundled: BTreeSet<String> = match &skills.bundled_manifest {
        Some(bm) => read_bundled_manifest(view, &dir.join(bm)),
        None => BTreeSet::new(),
    };
    let entries = match view.list(dir) {
        Ok(list) => list,
        Err(e) if Code::OutOfScope.is(&e) => {
            DeclarativeAdapter::skip(
                set,
                dir,
                SkipReason::OutOfScope,
                "skills dir outside read scope",
            );
            return Ok(());
        }
        Err(e) => return Err(e),
    };
    for name in entries {
        let entry_path = dir.join(&name);
        if skills.ignore.iter().any(|pat| glob_match(pat, &name)) || bundled.contains(&name) {
            DeclarativeAdapter::skip(
                set,
                &entry_path,
                SkipReason::OtherTool,
                "built-in or ignored skill entry",
            );
            continue;
        }
        if !try_import_skill(&name, &entry_path, view, set)? && skills.categories {
            // Hermes categorized skill subdirectories: `<skills>/<category>/<skill>/SKILL.md`
            if let Ok(sub) = view.list(&entry_path) {
                for sub_name in sub {
                    let sub_path = entry_path.join(&sub_name);
                    if skills.ignore.iter().any(|pat| glob_match(pat, &sub_name))
                        || bundled.contains(&sub_name)
                    {
                        DeclarativeAdapter::skip(
                            set,
                            &sub_path,
                            SkipReason::OtherTool,
                            "built-in or ignored skill entry",
                        );
                        continue;
                    }
                    try_import_skill(&sub_name, &sub_path, view, set)?;
                }
            }
        }
    }
    Ok(())
}

// Propagate unexpected I/O errors and report a link at its install location. Once
// the scope has refused it, do not retry it as a category directory.
fn try_import_skill(
    name: &str,
    dir: &Path,
    view: &dyn ReadOnlyView,
    set: &mut ImportSet,
) -> Result<bool> {
    let file = dir.join("SKILL.md");
    match view.stat(&file) {
        Ok(None) => Ok(false),
        Ok(Some(_)) => {
            import_one_skill(name, dir, &file, view, set)?;
            Ok(true)
        }
        Err(e) if Code::OutOfScope.is(&e) => {
            DeclarativeAdapter::skip(
                set,
                dir,
                SkipReason::OutOfScope,
                "skill link leaves the read scope",
            );
            Ok(true)
        }
        Err(e) => Err(e),
    }
}

fn read_bundled_manifest(view: &dyn ReadOnlyView, path: &Path) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let Ok(Some(bytes)) = view.read(path) else {
        return out;
    };
    let Ok(text) = std::str::from_utf8(&bytes) else {
        return out;
    };
    if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(text) {
        if let Some(arr) = map.get("skills").and_then(Value::as_array) {
            for v in arr {
                if let Some(s) = v.as_str() {
                    out.insert(s.to_string());
                }
            }
            return out;
        }
        for k in map.keys() {
            out.insert(k.clone());
        }
        return out;
    }
    for line in text.lines() {
        let trimmed = line.trim();
        if !trimmed.is_empty() && !trimmed.starts_with('#') {
            // Both the original one-name-per-line and name:hash formats.
            let name = trimmed
                .split_once(':')
                .map_or(trimmed, |(name, _)| name.trim());
            if !name.is_empty() {
                out.insert(name.to_string());
            }
        }
    }
    out
}

fn import_one_skill(
    name: &str,
    skill_dir: &Path,
    skill_md: &Path,
    view: &dyn ReadOnlyView,
    set: &mut ImportSet,
) -> Result<()> {
    let Some(bytes) = read_or_skip(view, skill_md, set)? else {
        return Ok(());
    };
    let Ok(text) = std::str::from_utf8(&bytes) else {
        DeclarativeAdapter::skip(
            set,
            skill_md,
            SkipReason::Unsupported,
            "SKILL.md is not UTF-8",
        );
        return Ok(());
    };
    let mut effects = skill_text_effects(name, "SKILL.md", None, text);
    for effect in &mut effects.0 {
        effect.path = Some(skill_md.display().to_string());
    }
    let dir_stat = view.stat(skill_dir)?;
    let id = normalize_id(name);
    let column = column_with_effects(Column::Common, &effects);
    set.items.push(ImportItem {
        kind: EntryKind::Skill,
        id,
        source: SourceRef {
            path: skill_dir.to_path_buf(),
            locator: None,
            link: dir_stat.and_then(|s| s.link),
            sha256: sha256_hex(&bytes),
        },
        class: ImportClass::External,
        load: None,
        when: None,
        column,
        content: ImportContent::Skill {
            root: skill_dir.to_path_buf(),
        },
        effects,
        secrets: Vec::new(),
        untranslatable: Vec::new(),
    });
    Ok(())
}

fn import_mcp_file(
    path: &Path,
    codec: &McpCodec,
    portable_x_keys: &[String],
    view: &dyn ReadOnlyView,
    set: &mut ImportSet,
) -> Result<()> {
    let stat = match view.stat(path) {
        Ok(Some(s)) => s,
        Ok(None) => return Ok(()),
        Err(e) if Code::OutOfScope.is(&e) => {
            DeclarativeAdapter::skip(set, path, SkipReason::OutOfScope, "outside the read scope");
            return Ok(());
        }
        Err(e) => return Err(e),
    };
    if stat.kind == NodeKind::Dir {
        return Ok(());
    }
    let Some(bytes) = read_or_skip(view, path, set)? else {
        return Ok(());
    };
    let Ok(text) = std::str::from_utf8(&bytes) else {
        DeclarativeAdapter::skip(set, path, SkipReason::Unsupported, "not UTF-8 text");
        return Ok(());
    };
    let decoded = codec.decode_document(text, Some(path.display().to_string()), portable_x_keys)?;
    let file_sha = sha256_hex(&bytes);
    for entry in decoded {
        let id = normalize_id(&entry.id);
        let column = if !entry.secrets.is_empty() {
            Column::Attention {
                reason: "contains secret handle(s) requiring review".into(),
            }
        } else if !entry.untranslatable.is_empty() {
            Column::Attention {
                reason: format!(
                    "native fields left in place: {}",
                    entry.untranslatable.join(", ")
                ),
            }
        } else {
            Column::Common
        };
        set.items.push(ImportItem {
            kind: EntryKind::Mcp,
            id,
            source: SourceRef {
                path: path.to_path_buf(),
                locator: Some(codec.server_pointer(&entry.id)),
                link: stat.link.clone(),
                sha256: file_sha.clone(),
            },
            class: ImportClass::External,
            load: None,
            when: None,
            column,
            content: ImportContent::Mcp {
                fields: entry.fields,
            },
            effects: entry.effects,
            secrets: entry.secrets,
            untranslatable: entry.untranslatable,
        });
    }
    Ok(())
}

/// Convert a native entry name into a valid format-1 ID when possible.
fn normalize_id(raw: &str) -> String {
    if is_id(raw) {
        return raw.to_string();
    }
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !out.is_empty() && !prev_dash {
            out.push('-');
            prev_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() || !out.as_bytes()[0].is_ascii_lowercase() {
        out.insert_str(0, "item-");
    }
    if out.len() > 64 {
        out.truncate(64);
        while out.ends_with('-') {
            out.pop();
        }
    }
    out
}

fn build_note_block(
    notes: &[&crate::v2::contract::ResolvedNote],
    indexes: &[&crate::v2::contract::ResolvedOnDemand],
    detectors: &[scan::Detector],
    path: &Path,
    effects: &mut Effects,
    degradations: &mut Vec<Degradation>,
    check_block_markers: bool,
) -> (String, Vec<FragmentSource>, u64) {
    let mut body = String::new();
    let mut sources = Vec::new();
    let mut index_chars: u64 = 0;

    for (i, note) in notes.iter().enumerate() {
        if check_block_markers {
            let collides = note.body.lines().any(|line| {
                let line = line.trim();
                line == marked::START || line == marked::END || marked_note(line).is_some()
            });
            if collides {
                degradations.push(Degradation {
                    item: note.id.clone(),
                    support: Support::Blocked,
                    reason: "the note contains a Continuo block marker line".into(),
                });
            }
        }
        effects.extend(DeclarativeAdapter::effects_of(
            detectors, &note.body, path, &note.id,
        ));
        if i > 0 {
            body.push('\n');
        }
        body.push_str(&note_marker(&note.id));
        body.push('\n');
        body.push_str(&note.body);
        if !note.body.is_empty() && !note.body.ends_with('\n') {
            body.push('\n');
        }
        sources.push(FragmentSource {
            kind: EntryKind::Note,
            id: note.id.clone(),
            layer: note.layer,
            sha256: note.sha256.clone(),
        });
    }

    if !indexes.is_empty() {
        if !body.is_empty() {
            body.push('\n');
        }
        for od in indexes {
            let line = format!("- {}: {} ({})\n", od.title, od.when, od.path.display());
            effects.extend(DeclarativeAdapter::effects_of(
                detectors, &line, path, &od.id,
            ));
            index_chars += line.chars().count() as u64;
            body.push_str(&line);
            sources.push(FragmentSource {
                kind: EntryKind::Note,
                id: od.id.clone(),
                layer: od.layer,
                sha256: od.sha256.clone(),
            });
        }
    }

    (body, sources, index_chars)
}

/// What stands before a note that is installed as a skill to be read on demand.
pub(crate) fn on_demand_head(id: &str, when: &str) -> String {
    let when = when.replace('\\', "\\\\").replace('"', "\\\"");
    format!("---\nname: {id}\ndescription: \"{when}\"\n---\n")
}

fn render_on_demand_skill(od: &crate::v2::contract::ResolvedOnDemand) -> String {
    let mut out = on_demand_head(&od.id, &od.when);
    out.push_str(&od.body);
    if !od.body.is_empty() && !od.body.ends_with('\n') {
        out.push('\n');
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn finish_plan<'a, F, G>(
    target: &ResolvedTarget,
    agent_id: &str,
    body: &'a VariantBody,
    mcp_x_schema: &ExtensionSchema,
    instance: &Instance,
    profile: Option<&str>,
    mut ops: Vec<PlanOp>,
    mut effects: Effects,
    mut degradations: Vec<Degradation>,
    resident_chars: u64,
    index_chars: u64,
    manual_steps: Vec<String>,
    mcp_tpl: F,
    resolve_tpl: G,
) -> Result<Plan>
where
    F: Fn(&'a schema::Mcp, &Path) -> &'a str,
    G: Fn(&str, &Path, Option<&str>) -> Result<Option<(PathBuf, String)>>,
{
    for mcp in &target.mcp {
        let Some(mcp_cfg) = &body.mcp else {
            degradations.push(Degradation {
                item: mcp.id.clone(),
                support: Support::Blocked,
                reason: "MCP servers are not declared by this manifest".into(),
            });
            continue;
        };
        let tpl = mcp_tpl(mcp_cfg, &instance.home);
        let Some((root, rel)) = resolve_tpl(tpl, &instance.home, profile)? else {
            degradations.push(Degradation {
                item: mcp.id.clone(),
                support: Support::Blocked,
                reason: "MCP file requires a native_profile".into(),
            });
            continue;
        };
        let mcp_path = DeclarativeAdapter::join_rel(&root, &rel);
        let extra_x = match mcp.fields.get("x").and_then(Value::as_object) {
            Some(x_map) => Some(mcp_x_schema.validate_mcp(x_map)?),
            None => None,
        };
        let encoded =
            mcp_cfg
                .codec
                .encode(mcp, Some(mcp_path.display().to_string()), extra_x.as_ref())?;
        for reason in encoded.unsupported {
            degradations.push(Degradation {
                item: mcp.id.clone(),
                support: Support::Blocked,
                reason,
            });
        }
        effects.extend(encoded.effects);
        if mcp_cfg.scope == "shared" && mcp.layer != Layer::Common {
            effects.0.push(Effect {
                kind: EffectKind::VisibilityExpansion,
                path: Some(mcp_path.display().to_string()),
                entry: Some(mcp.id.clone()),
                detail: format!(
                    "MCP 连接「{}」只给一个人格用，却要写进大家共用的配置",
                    mcp.id
                ),
            });
        }
        ops.push(PlanOp::new(
            FileOp::StructKey {
                path: mcp_path,
                format: mcp_cfg.codec.format,
                pointer: encoded.pointer,
                value: Some(encoded.entry),
            },
            vec![FragmentSource {
                kind: EntryKind::Mcp,
                id: mcp.id.clone(),
                layer: mcp.layer,
                sha256: mcp.sha256.clone(),
            }],
        ));
    }

    // Defensive check: ensure find_secret_handles is referenced cleanly if needed.
    let _ = find_secret_handles;

    let estimated_tokens = (resident_chars + index_chars) / 4;
    Ok(Plan {
        target: target.id.clone(),
        agent: agent_id.to_string(),
        ops,
        effects,
        degradations,
        budget: Budget {
            resident_chars,
            index_chars,
            estimated_tokens,
        },
        manual_steps,
    })
}

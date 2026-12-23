//! Expand the bindings of a layout into landings (core-model 5.3, format v1 section 4).
//!
//! Input is a [`Reviewed`] library, so a layout that was edited or added by hand after review
//! is never read, and this machine's [`Selection`]. Output is one [`Landing`] per expanded
//! target ID, each with an empty [`ResolvedTarget`] binding (agent, root, native profile,
//! persona, install mode, options): `compose::resolve` fills in the five resource lists.
//!
//! Three cases are decided here and nowhere else:
//!
//! * **Priority.** Variables: `local.toml` over layout. Install mode: local per-target over the
//!   binding's `install` over the layout's `per_agent` over its default over `symlink`. Persona:
//!   local `set_override` over the binding.
//! * **Missing variable.** The landing is [`Status::Pending`] and nothing is written for it; the
//!   others of the layout go on.
//! * **Layout deleted or renamed.** [`LayoutState::Missing`]: nothing is applied, no other layout
//!   is chosen for the person, and the available layouts are listed.
//!
//! A binding with `native_profiles` becomes a shared root `<id>` that never carries a persona
//! and one increment `<id>/<profile>` per profile. A persona cannot be given to the root, by the
//! layout or by `set_override`, because every profile reads it; the same holds for the plain
//! binding of an agent whose instruction file every profile reads ([`Rules`]).
use super::{expand_path, local::Selection, variable, Fail};
use crate::{
    format_v1::{self, Install, Layout},
    v2::{
        contract::{digest_json, is_id, redact, Code, Layer, ResolvedTarget, SkillInstall},
        library::Reviewed,
    },
    Result,
};
use serde::Serialize;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

/// Check of `targets.x.<agent>` against the agent's trusted manifest. B3 supplies it; `None`
/// in [`Rules`] means no manifest is available, so any option table stops its landing.
pub type OptionCheck =
    fn(agent: &str, options: &toml::Table) -> Result<serde_json::Map<String, Value>>;

#[derive(Debug, Clone)]
pub struct Rules {
    /// Agents whose default-profile instruction file is read by every native profile (Codex:
    /// `AGENTS.md`, manifest `instructions.scope = "shared"`). A persona never goes there.
    pub shared_instructions: BTreeSet<String>,
    pub options: Option<OptionCheck>,
}

impl Default for Rules {
    /// Until manifests declare the scope themselves: Codex only.
    fn default() -> Self {
        Self {
            shared_instructions: ["codex".to_owned()].into(),
            options: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Expansion {
    pub layout: String,
    pub state: LayoutState,
    /// Non-sensitive variables with a value on this machine, paths already absolute. This is
    /// what `compose::resolve` receives as `vars`.
    pub vars: BTreeMap<String, String>,
    /// Variables that are named but have no usable value here.
    pub unresolved: BTreeSet<String>,
    pub landings: Vec<Landing>,
    pub notices: Vec<Notice>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum LayoutState {
    Active,
    /// `layouts/<id>.toml` is not in the approved library: deleted or renamed.
    Missing {
        available: Vec<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Landing {
    /// Expanded target ID: the binding ID, or `<binding>/<profile>`.
    pub id: String,
    pub binding: String,
    pub agent: String,
    pub role: Role,
    pub status: Status,
    /// The empty binding. `None` only when the root could not be expanded.
    pub target: Option<ResolvedTarget>,
    /// The install mode someone chose explicitly (machine, binding or layout); `None` when
    /// nobody did. `target.install` falls back to `symlink`; the service asks the adapter
    /// host instead (`AdapterHost::skill_install`), so a manifest that prefers copies gets
    /// them (B6).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub requested_install: Option<SkillInstall>,
}

impl Landing {
    /// The binding to render, only when this landing may be written.
    pub fn ready(&self) -> Option<&ResolvedTarget> {
        self.target
            .as_ref()
            .filter(|_| matches!(self.status, Status::Ready))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Role {
    /// Common set plus at most one persona.
    Whole,
    /// Shared part of `native_profiles`: common set only, never a persona.
    ProfileRoot,
    /// One profile's persona on top of the shared root.
    ProfileIncrement { profile: String, root: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Status {
    Ready,
    /// Paused on this machine (`disabled`). Ownership stays; nothing is written or cleaned.
    Disabled,
    /// A variable has no value on this machine: shown as "to set up", nothing is written.
    Pending {
        missing: Vec<String>,
    },
    Blocked {
        reason: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "notice", rename_all = "snake_case")]
pub enum Notice {
    /// `local.toml` names a target this layout does not expand to. It has no effect here.
    StaleLocal { setting: String, id: String },
}

impl Expansion {
    pub fn get(&self, id: &str) -> Option<&Landing> {
        self.landings.iter().find(|l| l.id == id)
    }

    /// Landings that may be written now, in layout order.
    pub fn ready(&self) -> impl Iterator<Item = &Landing> {
        self.landings.iter().filter(|l| l.ready().is_some())
    }

    /// The expansion of a layout that exists. A missing layout pauses everything: the error
    /// lists the layouts to choose from and none is chosen for the person.
    pub fn require_active(&self) -> Result<&Self> {
        match &self.state {
            LayoutState::Active => Ok(self),
            LayoutState::Missing { available } => Err(Code::Blocked
                .err(
                    "the selected layout no longer exists; nothing is applied until another \
                     layout is chosen",
                )
                .details(serde_json::json!({"layout": self.layout, "available": available}))),
        }
    }

    pub fn digest(&self) -> Result<String> {
        digest_json(self)
    }
}

/// Expand the layout this machine selected.
pub fn expand(
    view: &Reviewed<'_>,
    home: &Path,
    selection: &Selection,
    rules: &Rules,
) -> Result<Expansion> {
    let layout = selection
        .layout
        .as_deref()
        .ok_or_else(|| Code::NotFound.err("no layout is selected on this machine yet"))?;
    expand_layout(view, layout, home, selection, rules)
}

/// Expand any layout of the library with this machine's choices (for previews and lists).
pub fn expand_layout(
    view: &Reviewed<'_>,
    layout: &str,
    home: &Path,
    selection: &Selection,
    rules: &Rules,
) -> Result<Expansion> {
    if !home.is_absolute() {
        return Err(Code::OutOfScope.err("the home directory must be absolute"));
    }
    if !is_id(layout) {
        return Err(Code::InvalidFormat.err("invalid layout ID"));
    }
    selection.validate()?;
    let path = format!("layouts/{layout}.toml");
    if !view.contains(&path) {
        view.recheck()?;
        return Ok(Expansion {
            layout: layout.into(),
            state: LayoutState::Missing {
                available: available(view)?,
            },
            vars: BTreeMap::new(),
            unresolved: BTreeSet::new(),
            landings: vec![],
            notices: vec![],
        });
    }
    let spec: Layout = view.parse(&path)?;
    let known = |set: &str| view.contains(&format!("sets/{set}.toml"));
    let expansion = expand_spec(
        &spec,
        layout,
        (view.library().common(), &known),
        home,
        selection,
        rules,
    )?;
    view.recheck()?;
    Ok(expansion)
}

/// Expand a parsed layout, including one that is only planned (an import previews where its
/// entries will land before the layout is written). `sets` is the common set and whether a set
/// exists.
pub(crate) fn expand_spec(
    spec: &Layout,
    layout: &str,
    (common, known): (&str, &dyn Fn(&str) -> bool),
    home: &Path,
    selection: &Selection,
    rules: &Rules,
) -> Result<Expansion> {
    let (vars, unresolved) = resolve_vars(&spec.vars, &selection.vars, home);

    let defaults = spec.skills.as_ref();
    let per_agent = defaults.and_then(|s| s.per_agent.as_ref());
    let mut landings = Vec::new();
    let mut roots = BTreeSet::new();
    for binding in &spec.targets {
        // The explicit choice, if any: this machine, the binding, the layout's per-agent value,
        // the layout default. `None` lets the adapter's manifest pick (D1 calls
        // `AdapterHost::skill_install` with it before rendering).
        let requested = |id: &str| {
            selection
                .install
                .get(id)
                .copied()
                .or(binding.install.as_ref().map(mode))
                .or(per_agent.and_then(|m| m.get(&binding.agent)).map(mode))
                .or(defaults.and_then(|s| s.install.as_ref()).map(mode))
        };
        let install = |id: &str| requested(id).unwrap_or(SkillInstall::Symlink);
        let root_dir = expand_path(&binding.home, home, &spec.vars, &selection.vars, true);
        // Options are the binding's, shared by every landing it expands to.
        let options = options(binding, rules);
        let drafts: Vec<(String, Role, Option<String>, Option<String>)> =
            match &binding.native_profiles {
                Some(profiles) => {
                    roots.insert(binding.id.clone());
                    std::iter::once((binding.id.clone(), Role::ProfileRoot, None, None))
                        .chain(profiles.iter().map(|(profile, set)| {
                            (
                                format!("{}/{profile}", binding.id),
                                Role::ProfileIncrement {
                                    profile: profile.clone(),
                                    root: binding.id.clone(),
                                },
                                Some(profile.clone()),
                                Some(set.clone()),
                            )
                        }))
                        .collect()
                }
                None => vec![(
                    binding.id.clone(),
                    Role::Whole,
                    binding.native_profile.clone(),
                    binding.set.clone(),
                )],
            };
        for (id, role, native_profile, set) in drafts {
            let persona = if role == Role::ProfileRoot {
                None
            } else {
                match selection.set_override.get(&id) {
                    Some(name) => {
                        if !is_id(name) || name == common || !known(name) {
                            return Err(Code::InvalidFormat
                                .err("local.toml: a persona override names no persona set"));
                        }
                        Some(name.clone())
                    }
                    None => set,
                }
            };
            let target = root_dir.as_ref().ok().map(|dir| ResolvedTarget {
                layout: layout.into(),
                id: id.clone(),
                agent: binding.agent.clone(),
                home: dir.clone(),
                native_profile: native_profile.clone(),
                persona: persona.clone(),
                install: install(&id),
                always: vec![],
                on_demand: vec![],
                manual: vec![],
                skills: vec![],
                mcp: vec![],
                extension: options.as_ref().ok().cloned().unwrap_or_default(),
            });
            let blocked = |reason: &str| Status::Blocked {
                reason: reason.into(),
            };
            let status = if selection.disabled.contains(&id) {
                Status::Disabled
            } else if let Err(reason) = &options {
                blocked(reason)
            } else if persona.is_some()
                && native_profile.is_none()
                && rules.shared_instructions.contains(&binding.agent)
            {
                blocked(
                    "a persona would be written into an instruction file every profile of this \
                     agent reads; give it native_profiles instead",
                )
            } else {
                match &root_dir {
                    Ok(_) => Status::Ready,
                    Err(Fail::Missing(name)) => Status::Pending {
                        missing: vec![name.clone()],
                    },
                    Err(Fail::Other(err)) => blocked(&redact::redact(&err.message)),
                }
            };
            landings.push(Landing {
                requested_install: requested(&id),
                id,
                binding: binding.id.clone(),
                agent: binding.agent.clone(),
                role,
                status,
                target,
            });
        }
    }
    // A persona on the shared root would reach every profile. The format check refuses it in
    // `local.toml`; refuse it here too, whoever built the selection.
    if let Some(id) = selection.set_override.keys().find(|id| roots.contains(*id)) {
        return Err(Code::Blocked
            .err(
                "a persona cannot be given to the shared root of native profiles; every \
                 profile would read it",
            )
            .details(serde_json::json!({"target": id})));
    }
    let ids: BTreeSet<&str> = landings.iter().map(|l| l.id.as_str()).collect();
    let mut notices = Vec::new();
    for (setting, named) in [
        ("disabled", selection.disabled.iter().collect::<Vec<_>>()),
        ("set_override", selection.set_override.keys().collect()),
        ("skills.per_target", selection.install.keys().collect()),
    ] {
        for id in named.into_iter().filter(|id| !ids.contains(id.as_str())) {
            notices.push(Notice::StaleLocal {
                setting: setting.into(),
                id: id.clone(),
            });
        }
    }
    Ok(Expansion {
        layout: layout.into(),
        state: LayoutState::Active,
        vars,
        unresolved,
        landings,
        notices,
    })
}

fn mode(install: &Install) -> SkillInstall {
    match install {
        Install::Copy => SkillInstall::Copy,
        Install::Symlink => SkillInstall::Symlink,
    }
}

/// Validated option table, or the fixed reason this landing stops.
fn options(
    binding: &format_v1::Target,
    rules: &Rules,
) -> std::result::Result<serde_json::Map<String, Value>, String> {
    let Some(table) = binding.x.get(&binding.agent).filter(|t| !t.is_empty()) else {
        return Ok(Default::default());
    };
    match rules.options {
        None => {
            Err("target options need the agent's trusted manifest, which is not available".into())
        }
        Some(check) => check(&binding.agent, table)
            .map_err(|err| format!("target options refused: {}", redact::redact(&err.message))),
    }
}

/// Layout variables overlaid by local ones, each turned into the value `compose` can use.
/// A value that is a path (`~/…`, `${home}`, `${var:…}`) becomes absolute; anything else is
/// used as written. A variable that cannot be read is left out and reported.
fn resolve_vars(
    defaults: &BTreeMap<String, String>,
    overrides: &BTreeMap<String, String>,
    home: &Path,
) -> (BTreeMap<String, String>, BTreeSet<String>) {
    let mut vars = BTreeMap::new();
    let mut unresolved = BTreeSet::new();
    for name in defaults.keys().chain(overrides.keys()) {
        if !variable(name) {
            unresolved.insert(name.clone());
            continue;
        }
        let raw = overrides
            .get(name)
            .or_else(|| defaults.get(name))
            .filter(|v| !v.is_empty());
        let value = match raw {
            None => None,
            Some(raw) if !(raw.contains("${") || raw == "~" || raw.starts_with("~/")) => {
                Some(raw.clone())
            }
            Some(raw) => expand_path(raw, home, defaults, overrides, true)
                .ok()
                .and_then(|p| p.to_str().map(str::to_owned)),
        };
        match value {
            Some(value) => {
                vars.insert(name.clone(), value);
            }
            None => {
                unresolved.insert(name.clone());
            }
        }
    }
    (vars, unresolved)
}

/// IDs of the layouts of the approved library, sorted. Only approved files count: an untracked
/// `layouts/*.toml` is not a layout.
fn available(view: &Reviewed<'_>) -> Result<Vec<String>> {
    let dir = view.library().root().join("layouts");
    let mut ids = Vec::new();
    match fs::read_dir(&dir) {
        Ok(entries) => {
            for entry in entries {
                let name = entry?.file_name();
                if let Some(id) = name.to_str().and_then(|n| n.strip_suffix(".toml")) {
                    if is_id(id) && view.contains(&format!("layouts/{id}.toml")) {
                        ids.push(id.to_owned());
                    }
                }
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => (),
        Err(err) => return Err(err.into()),
    }
    ids.sort();
    Ok(ids)
}

/// A persona increment keeps only what the persona adds to the shared root.
///
/// `full` is `compose::resolve` over common + persona, so conflicts between the two are
/// found; `root` is the composition of the shared root (common only). Resident and on-demand
/// notes, skills and connections of the common layer, and manual notes the root already lists,
/// are dropped: the root renders them once for every profile.
pub fn increment(mut full: ResolvedTarget, root: &ResolvedTarget) -> ResolvedTarget {
    full.always.retain(|n| n.layer != Layer::Common);
    full.on_demand.retain(|n| n.layer != Layer::Common);
    full.skills.retain(|s| s.layer != Layer::Common);
    full.mcp.retain(|m| m.layer != Layer::Common);
    full.manual.retain(|id| !root.manual.contains(id));
    full
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LayoutSummary {
    pub id: String,
    pub title: Option<String>,
    pub description: Option<String>,
    /// This is the layout the machine follows now.
    pub selected: bool,
    pub targets: Vec<TargetSummary>,
    /// Variables someone has to set on this machine before the layout is complete.
    pub needs: Vec<String>,
    /// Why this layout cannot be expanded here, in a fixed sentence.
    pub problem: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TargetSummary {
    pub id: String,
    pub agent: String,
    pub role: Role,
    pub status: Status,
}

/// Every layout of the approved library and what it would do on this machine. A new computer
/// picks any of them; one that cannot be expanded is listed with its problem, not hidden.
pub fn list(
    view: &Reviewed<'_>,
    home: &Path,
    selection: &Selection,
    rules: &Rules,
) -> Result<Vec<LayoutSummary>> {
    let mut out = Vec::new();
    for id in available(view)? {
        let mut summary = LayoutSummary {
            selected: selection.layout.as_deref() == Some(id.as_str()),
            id: id.clone(),
            title: None,
            description: None,
            targets: vec![],
            needs: vec![],
            problem: None,
        };
        // A layout that cannot be read or expanded is listed with its problem, not hidden.
        match view.parse::<Layout>(&format!("layouts/{id}.toml")) {
            Ok(spec) => {
                summary.title = spec.title;
                summary.description = spec.description;
            }
            Err(err) => summary.problem = Some(redact::redact(&err.message)),
        }
        if summary.problem.is_none() {
            match expand_layout(view, &id, home, selection, rules) {
                Ok(expansion) => {
                    let mut needs = BTreeSet::new();
                    for landing in &expansion.landings {
                        if let Status::Pending { missing } = &landing.status {
                            needs.extend(missing.iter().cloned());
                        }
                        summary.targets.push(TargetSummary {
                            id: landing.id.clone(),
                            agent: landing.agent.clone(),
                            role: landing.role.clone(),
                            status: landing.status.clone(),
                        });
                    }
                    summary.needs = needs.into_iter().collect();
                }
                Err(err) => summary.problem = Some(redact::redact(&err.message)),
            }
        }
        out.push(summary);
    }
    Ok(out)
}

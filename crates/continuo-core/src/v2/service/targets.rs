//! Targets of this machine, from the approved library only (D1).
//!
//! Every handler that renders, inspects or previews a target goes through here:
//! 1. `Approved::load` pins the library to `main`'s inventory (`Staging::approved_entries`),
//!    refuses an active worktree with unreviewed changes, and `view` opens it as B1's
//!    `Reviewed` (inventory and bytes rechecked at use time);
//! 2. `expansion` expands the layout `local.toml` selects with this machine's choices (B2:
//!    variables, paused targets, persona overrides, per-target install modes);
//! 3. `resolve` turns one ready landing into what an adapter renders: the root must be one
//!    this machine approved, the instance is detected with its probed version, a non-empty
//!    shadowing file pauses it (B5), the install mode comes from the adapter host (B6), and the
//!    five resource lists come from `compose::resolve` (B1).
use super::{
    import_ops::instances_at,
    state::{
        active, checked, reviewed_head, trusted_staging, Active, Landing as Approval, Landings,
        LocalChoice,
    },
    ServiceEnv,
};
use crate::{
    v2::{
        adapter::{self, host::AdapterHost},
        compose::{self, Composition},
        contract::{error::Code, Instance, RepoEntry, ResolvedTarget},
        layout::single::{self, Expansion, Landing, Rules, Selection},
        library::Reviewed,
    },
    Result,
};
use serde_json::{json, Map, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};

/// The library this machine trusts, pinned to the approved commit.
pub(super) struct Approved {
    pub active: Active,
    pub head: String,
    pub entries: BTreeMap<String, RepoEntry>,
}

impl Approved {
    pub fn load(env: &ServiceEnv) -> Result<Self> {
        let active = active(env)?;
        let head = reviewed_head(env, &active.state)?;
        let staging = trusted_staging(env, &active.state);
        let entries = staging.approved_entries(&head)?;
        // Approved files and every library file present in the worktree: an edit, a deletion
        // and an untracked file (B1 refuses any inventory the reviewed commit does not have)
        // are reported together, by path.
        let mut paths: BTreeSet<String> = entries.keys().cloned().collect();
        paths.extend(crate::format_v1::inventory(&active.state.repo)?);
        let paths: Vec<String> = paths.into_iter().collect();
        let differ = staging.unreviewed(&active.state.repo, &head, &paths)?;
        if !differ.is_empty() {
            return Err(Code::Blocked
                .err(
                    "the active worktree has changes that were never reviewed; nothing is rendered",
                )
                .details(json!({"paths": differ})));
        }
        Ok(Self {
            active,
            head,
            entries,
        })
    }

    /// B1's view of the approved inventory; refuses an untracked or edited file.
    pub fn view(&self) -> Result<Reviewed<'_>> {
        self.active.library.reviewed(&self.entries)
    }

    /// The selected layout and this machine's choices; stops on settings not honoured yet.
    pub fn local(&self) -> Result<&LocalChoice> {
        let local = self.active.local.as_ref().ok_or_else(|| {
            Code::NotFound.err("no layout is selected on this machine yet; import first")
        })?;
        if local.unsupported {
            return Err(Code::Blocked.err(
                "local.toml uses a setting this release cannot honour yet; nothing is rendered",
            ));
        }
        Ok(local)
    }

    /// This machine's choices, or none yet (a machine that has not picked a layout).
    pub fn selection(&self) -> Selection {
        self.active
            .local
            .as_ref()
            .map(|l| l.selection.clone())
            .unwrap_or_default()
    }

    pub fn expansion(&self, env: &ServiceEnv, view: &Reviewed<'_>) -> Result<Expansion> {
        let expansion = single::expand(view, env.home(), &self.local()?.selection, &rules())?;
        expansion.require_active()?;
        Ok(expansion)
    }
}

/// Layout rules: target options are checked against the trusted manifest of their agent.
pub(super) fn rules() -> Rules {
    Rules {
        options: Some(check_options),
        ..Rules::default()
    }
}

fn check_options(agent: &str, options: &toml::Table) -> Result<Map<String, Value>> {
    let value = serde_json::to_value(options)?;
    let map = value
        .as_object()
        .ok_or_else(|| Code::InvalidFormat.err("target options must be a table"))?;
    // Validation reads only the compiled-in or trusted manifest, never a home directory.
    AdapterHost::new(PathBuf::from("/")).validate_target_extension(agent, map)
}

/// The target a call addresses: the requested one, or the layout's only landing.
pub(super) fn pick(expansion: &Expansion, requested: Option<&str>) -> Result<String> {
    if let Some(id) = requested {
        return expansion
            .get(id)
            .map(|l| l.id.clone())
            .ok_or_else(|| Code::NotFound.err("the selected layout has no such target"));
    }
    let ids: Vec<&str> = expansion.landings.iter().map(|l| l.id.as_str()).collect();
    match ids.as_slice() {
        [only] => Ok((*only).to_owned()),
        _ => Err(Code::InvalidParams
            .err("this layout has several targets; pass target")
            .details(json!({"targets": ids}))),
    }
}

/// The empty binding of a landing that may be written, or why not.
fn ready(landing: &Landing) -> Result<ResolvedTarget> {
    use single::expand::Status;
    match &landing.status {
        Status::Ready => landing
            .target
            .clone()
            .ok_or_else(|| Code::Internal.err("a ready landing without a target")),
        Status::Disabled => Err(Code::Blocked.err(
            "this target is paused on this machine (local.toml disabled); nothing is written",
        )),
        other => Err(Code::Blocked
            .err("this target cannot be rendered on this machine yet")
            .details(json!({"target": landing.id, "status": other}))),
    }
}

/// B1 composition of one landing without touching the machine (previews).
pub(super) fn compose_landing(
    view: &Reviewed<'_>,
    expansion: &Expansion,
    id: &str,
) -> Result<Composition> {
    let landing = expansion
        .get(id)
        .ok_or_else(|| Code::NotFound.err("the selected layout has no such target"))?;
    compose::resolve(view, ready(landing)?, None, &expansion.vars)
}

/// A landing ready to render on this machine.
pub(super) struct Resolved {
    pub instance: Instance,
    pub target: ResolvedTarget,
}

pub(super) fn resolve(
    env: &ServiceEnv,
    approved: &Approved,
    view: &Reviewed<'_>,
    expansion: &Expansion,
    id: &str,
) -> Result<Resolved> {
    let landing = expansion
        .get(id)
        .ok_or_else(|| Code::NotFound.err("the selected layout has no such target"))?;
    let mut target = ready(landing)?;
    checked(env, &target.home)?;
    let approval = Approval {
        layout: target.layout.clone(),
        id: target.id.clone(),
        agent: target.agent.clone(),
        home: target.home.clone(),
    };
    if !Landings::load(env, &approved.active.state)?.approves(&approval) {
        return Err(Code::Blocked.err(
            "the target's configuration root was never approved on this machine; import from it first",
        ));
    }
    let adapter = adapter::builtin(&target.agent)?;
    let instance = instances_at(env, adapter.as_ref(), &target.home)?
        .into_iter()
        .find(|i| i.native_profile == target.native_profile)
        .ok_or_else(|| Code::NotFound.err("no configuration of this agent at that root"))?;
    let host = AdapterHost::new(env.home());
    let shadowed = host.shadowed(&instance)?;
    if !shadowed.is_empty() {
        let shown: Vec<String> = shadowed
            .iter()
            .map(|p| match p.strip_prefix(env.home()) {
                Ok(rest) => format!("~/{}", rest.display()),
                Err(_) => p.display().to_string(),
            })
            .collect();
        return Err(Code::Blocked
            .err("another file replaces this agent's instruction file; the target is paused until it is removed or emptied")
            .details(json!({"target": target.id, "shadowed_by": shown})));
    }
    target.install = host.skill_install(&instance, landing.requested_install)?;
    let composed = compose::resolve(view, target, None, &expansion.vars)?;
    Ok(Resolved {
        instance,
        target: composed.target,
    })
}

/// Every landing of the selected layout that resolves on this machine, and why the others do
/// not (for status views).
pub(super) fn resolve_all(
    env: &ServiceEnv,
    approved: &Approved,
    view: &Reviewed<'_>,
    expansion: &Expansion,
) -> (Vec<Resolved>, Vec<(String, crate::Error)>) {
    let mut ok = Vec::new();
    let mut failed = Vec::new();
    for landing in &expansion.landings {
        match resolve(env, approved, view, expansion, &landing.id) {
            Ok(r) => ok.push(r),
            Err(e) => failed.push((landing.id.clone(), e)),
        }
    }
    (ok, failed)
}

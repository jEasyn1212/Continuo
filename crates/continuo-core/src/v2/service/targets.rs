//! Targets of this machine, from the approved library only (D1).
//!
//! Every handler that renders, inspects or previews a target goes through here:
//! 1. `Approved::load` pins the library to `main`'s inventory (`Staging::approved_entries`),
//!    refuses an active worktree with unreviewed changes, and `view` opens it as B1's
//!    `Reviewed` (inventory and bytes rechecked at use time);
//! 2. `expansion` expands the layout `local.toml` selects with this machine's choices (B2:
//!    variables, paused targets, persona overrides, per-target install modes);
//! 3. `resolve` turns one ready landing into what an adapter renders: the instance is
//!    detected with its probed version, a non-empty shadowing file pauses it (B5), the install
//!    mode comes from the adapter host (B6), and the five resource lists come from
//!    `compose::resolve` (B1). Whether this machine approved the landing is the effective
//!    ledger's business (C4): a landing it does not hold is a layout change for the caller.
//! 4. `landings_at` does the same for any commit of `main` on an isolated export (C4 hooks).
use super::{
    effective_ops,
    import_ops::instances_at,
    onlookers,
    state::{
        active, checked, held_back, reviewed_head, trusted_staging, Active, HeldBack, LocalChoice,
        RepoState,
    },
    ServiceEnv,
};
use crate::{
    v2::{
        adapter::{
            self,
            host::{AdapterHost, Answer, Stopped},
        },
        compose::{self, Composition, Unreadable},
        contract::{error::Code, Instance, RepoEntry, ResolvedTarget, TxLock},
        drift::left::missing,
        effective::{self, Ledger},
        effects::Slot,
        layout::single::{self, Expansion, Landing, Rules, Selection},
        library::{Library, Reviewed},
        secrets::sealed::{self, Opener},
    },
    Result,
};
use serde_json::{json, Map, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::Arc,
};

/// The library this machine trusts, pinned to the approved commit.
pub(super) struct Approved {
    pub active: Active,
    pub head: String,
    pub entries: BTreeMap<String, RepoEntry>,
}

/// The inventory of `commit`, after checking the active worktree holds exactly it.
fn checked_out(
    env: &ServiceEnv,
    active: &Active,
    commit: &str,
) -> Result<BTreeMap<String, RepoEntry>> {
    let staging = trusted_staging(env, &active.state);
    let entries = staging.approved_entries(commit)?;
    // Approved files and every library file present in the worktree: an edit, a deletion
    // and an untracked file (B1 refuses any inventory the reviewed commit does not have)
    // are reported together, by path.
    let mut paths: BTreeSet<String> = entries.keys().cloned().collect();
    paths.extend(crate::format_v1::inventory(&active.state.repo)?);
    let paths: Vec<String> = paths.into_iter().collect();
    let differ = staging.unreviewed(&active.state.repo, commit, &paths)?;
    if !differ.is_empty() {
        return Err(Code::Blocked
            .err("the active worktree has changes that were never reviewed; nothing is rendered")
            .details(json!({"paths": differ})));
    }
    Ok(entries)
}

impl Approved {
    pub fn load(env: &ServiceEnv) -> Result<Self> {
        let active = active(env)?;
        let head = reviewed_head(env, &active.state)?;
        let entries = checked_out(env, &active, &head)?;
        Ok(Self {
            active,
            head,
            entries,
        })
    }

    /// [`Self::load`] for a read of the library alone: while C4 holds the active worktree back,
    /// the version it is held at, with why. Nothing may be written from that.
    pub fn readable(env: &ServiceEnv) -> Result<(Self, Option<HeldBack>)> {
        let active = active(env)?;
        let Some(back) = held_back(env, &active.state)? else {
            return Ok((Self::load(env)?, None));
        };
        let entries = checked_out(env, &active, &back.checkout)?;
        let approved = Self {
            active,
            head: back.checkout.clone(),
            entries,
        };
        Ok((approved, Some(back)))
    }

    /// B1's view of the approved inventory; refuses an untracked or edited file. Encrypted
    /// entries stay closed: this is the view for operations that return library text.
    pub fn view(&self) -> Result<Reviewed<'_>> {
        self.active.library.reviewed(&self.entries)
    }

    /// [`Self::view`] with encrypted entries opened in memory, for rendering on this machine.
    /// What an operation returns from it goes through `secrets::sealed::Confidential`.
    pub fn opened(&self, env: &ServiceEnv) -> Result<Reviewed<'_>> {
        Ok(self.view()?.opened(Arc::new(Opener::new(env))))
    }

    /// The selected layout and this machine's choices; stops on settings not honoured yet.
    pub fn local(&self) -> Result<&LocalChoice> {
        self.active.choice()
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

/// What is live on this machine while C4 holds the active worktree back (review B N2): every
/// landing at its approved versions, from the effective ledger, rendered as the last round
/// rendered it. The worktree is still checked against the commit it is held at, since served
/// sources may read it.
pub(super) struct Live {
    pub active: Active,
    pub back: HeldBack,
    pub pairs: Vec<(Instance, ResolvedTarget)>,
}

impl Live {
    /// `None` unless the worktree is held back (see `state::HeldBack`).
    pub fn load(env: &ServiceEnv) -> Result<Option<Self>> {
        let active = active(env)?;
        let Some(back) = held_back(env, &active.state)? else {
            return Ok(None);
        };
        checked_out(env, &active, &back.checkout)?;
        let pairs = back.ledger.rendered(env.paths())?;
        Ok(Some(Self {
            active,
            back,
            pairs,
        }))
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
    /// Skills it should have and does not: the library's version cannot be read.
    pub unreadable: Unreadable,
    /// Those of them this machine installed before the library's got that way, and the commit of
    /// the version it has ([`Resolved::keep`]). They are in `target`.
    pub kept: BTreeMap<String, String>,
}

impl Resolved {
    /// Leave the version of an unreadable skill where this machine installed one. What stands in
    /// the agent's directory of a landing nobody applied here, or that was given back, is not
    /// that version.
    pub fn keep(&mut self, ledger: &Ledger, given_back: bool) {
        let id = &self.target.id;
        let Some(live) = ledger.landings.get(id) else {
            return;
        };
        if given_back || !ledger.started(id, &self.instance) || live.moved_to(&self.instance) {
            return;
        }
        for skill in &live.target.skills {
            let commit = live.commit_of(Slot::Skill, &skill.id);
            if let (true, Some(commit)) = (self.unreadable.contains_key(&skill.id), commit) {
                self.kept.insert(skill.id.clone(), commit.to_owned());
                self.target.skills.push(skill.clone());
            }
        }
    }
}

pub(super) fn resolve(
    env: &ServiceEnv,
    view: &Reviewed<'_>,
    expansion: &Expansion,
    id: &str,
) -> Result<Resolved> {
    let landing = expansion
        .get(id)
        .ok_or_else(|| Code::NotFound.err("the selected layout has no such target"))?;
    let mut target = ready(landing)?;
    checked(env, &target.home)?;
    let adapter = adapter::builtin(&target.agent)?;
    let instance = instances_at(env, adapter.as_ref(), &target.home)?
        .into_iter()
        .find(|i| i.native_profile == target.native_profile)
        .ok_or_else(|| Code::NotFound.err("no configuration of this agent at that root"))?;
    let host = env.adapters();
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
        unreadable: composed.unreadable,
        kept: BTreeMap::new(),
    })
}

/// Why nothing is written for the agent of `instance` now, whatever version `instance` was
/// recorded with; `None` when it may be written, and when its whole directory is gone: that is
/// not about its version.
pub(super) fn stopped(env: &ServiceEnv, instance: &Instance) -> Option<Stopped> {
    let mut now = instance.clone();
    match env.probes().ask(&instance.agent, env.guard()) {
        None => {}
        Some(Answer::Version(version)) => now.version = Some(version),
        Some(Answer::Unknown) if missing(&now.home, &now.home) => return None,
        Some(Answer::Unknown | Answer::Silent(_)) => now.version = None,
    }
    env.adapters().stopped(&now)
}

/// Whether this machine can tell what the agent of an approved landing reads now. The ledger
/// keeps the version it was approved with; while the agent is gone or its version cannot be
/// told, nothing it had is taken away, also when the layout drops the landing.
pub(super) fn judged(env: &ServiceEnv, landing: &effective::Landing) -> bool {
    let approved = &landing.instance;
    let now = adapter::builtin(&approved.agent)
        .and_then(|adapter| instances_at(env, adapter.as_ref(), &approved.home));
    let host = env.adapters();
    now.unwrap_or_default()
        .iter()
        .filter(|i| i.native_profile == approved.native_profile)
        .any(|i| {
            host.render(i, &landing.target)
                .is_ok_and(|r| !r.plan.blocked())
        })
}

/// Whether what a landing left at `place` can be told to be gone: like [`judged`], and also when
/// the whole directory of the agent is gone since. Never while the agent does not answer.
pub(super) fn tellable(env: &ServiceEnv, place: &effective::Landing) -> bool {
    let Instance { agent, home, .. } = &place.instance;
    let gone = || {
        env.probes().ask(agent, env.guard());
        missing(home, home) && !env.probes().silent(agent)
    };
    judged(env, place) || gone()
}

/// What the library and the layout give landing `id` at `instance` now, whether or not it may be
/// written: a paused agent still reads what is installed for it. Only for comparing.
pub(super) fn wanted(
    env: &ServiceEnv,
    view: &Reviewed<'_>,
    expansion: &Expansion,
    id: &str,
    instance: &Instance,
) -> Result<ResolvedTarget> {
    let landing = expansion.get(id).and_then(|l| Some((l, l.target.clone()?)));
    let (landing, mut target) =
        landing.ok_or_else(|| Code::NotFound.err("the selected layout has no such target"))?;
    target.install = env
        .adapters()
        .skill_install(instance, landing.requested_install)?;
    Ok(compose::resolve(view, target, None, &expansion.vars)?.target)
}

/// Every landing of the selected layout that resolves on this machine, and why the others do
/// not (for status views).
pub(super) fn resolve_all(
    env: &ServiceEnv,
    view: &Reviewed<'_>,
    expansion: &Expansion,
) -> (Vec<Resolved>, Vec<(String, crate::Error)>) {
    let mut ok = Vec::new();
    let mut failed = Vec::new();
    for landing in &expansion.landings {
        match resolve(env, view, expansion, &landing.id) {
            Ok(r) => ok.push(r),
            Err(e) => failed.push((landing.id.clone(), e)),
        }
    }
    (ok, failed)
}

/// Every landing of this machine at `commit` of `main` (C4 `Hooks::landings`): the commit is
/// exported into a private scratch directory, opened as B1's `Reviewed` with that commit's
/// inventory, expanded with this machine's current choices and composed. Worktree-backed
/// sources are then pointed at the active worktree, where agents read them once the round has
/// switched to that commit. A landing that does not resolve here (paused, agent missing,
/// shadowed) is left out, which C4 treats as a layout change.
pub(super) fn landings_at(
    env: &ServiceEnv,
    lock: &TxLock,
    state: &RepoState,
    selection: &Selection,
    commit: &str,
) -> Result<Vec<(Instance, ResolvedTarget)>> {
    let ready = landed_at(env, lock, state, selection, commit)?.ready;
    Ok(ready.into_iter().map(|r| (r.instance, r.target)).collect())
}

/// The landings of a commit, and those left out because an encrypted entry they use cannot be
/// opened on this machine: never a layout change, only a pause with a reason.
pub(super) struct Landed {
    pub ready: Vec<Resolved>,
    pub unopened: Vec<Unopened>,
    /// Every landing the layout has that is not in `ready`, with its root when that is known:
    /// paused, agent missing, shadowed or unopened. Also those it no longer has whose agent
    /// cannot be judged now.
    pub absent: BTreeMap<String, Option<PathBuf>>,
    /// Those of `absent` that are not `unopened`, with the reason.
    pub failed: Vec<Failed>,
    /// Every landing of the layout, whatever became of it.
    pub listed: BTreeMap<String, Instance>,
}

pub(super) struct Failed {
    pub id: String,
    pub agent: String,
    /// `None` when the layout's root could not be worked out here.
    pub home: Option<PathBuf>,
    /// This machine paused it.
    pub disabled: bool,
    pub error: crate::Error,
}

pub(super) struct Unopened {
    pub instance: Instance,
    /// The landing's binding, without entries.
    pub target: ResolvedTarget,
    pub error: crate::Error,
}

pub(super) fn landed_at(
    env: &ServiceEnv,
    lock: &TxLock,
    state: &RepoState,
    selection: &Selection,
    commit: &str,
) -> Result<Landed> {
    let staging = trusted_staging(env, state);
    let entries = staging.approved_entries(commit)?;
    let export = staging.export(lock, commit)?;
    let library = Library::open(export.path())?;
    if library.repo_id() != state.repo_id {
        return Err(Code::RepoMismatch.err("that commit holds a different library"));
    }
    let view = library
        .reviewed(&entries)?
        .opened(Arc::new(Opener::new(env)));
    let expansion = single::expand(&view, env.home(), selection, &rules())?;
    let (resolved, failed) = resolve_all(env, &view, &expansion);
    let mut absent: BTreeMap<_, _> = failed
        .iter()
        .map(|(id, _)| {
            let target = expansion.get(id).and_then(|l| l.target.as_ref());
            (id.clone(), target.map(|t| t.home.clone()))
        })
        .collect();
    for (id, landing) in &effective_ops::ledger(env)?.landings {
        if expansion.get(id).is_none() && !judged(env, landing) {
            absent.insert(id.clone(), Some(landing.instance.home.clone()));
        }
    }
    let (closed, failed): (Vec<_>, Vec<_>) = failed
        .into_iter()
        .partition(|(_, error)| sealed::refused(error));
    let failed = failed
        .into_iter()
        .filter_map(|(id, error)| {
            let landing = expansion.get(&id)?;
            Some(Failed {
                agent: landing.agent.clone(),
                home: landing.target.as_ref().map(|t| t.home.clone()),
                disabled: landing.status == single::expand::Status::Disabled,
                id,
                error,
            })
        })
        .collect();
    let unopened = closed
        .into_iter()
        .filter_map(|(id, error)| {
            let target = expansion.get(&id)?.target.clone()?;
            Some(Unopened {
                instance: Instance {
                    agent: target.agent.clone(),
                    home: target.home.clone(),
                    native_profile: target.native_profile.clone(),
                    version: None,
                    read_only: false,
                },
                target,
                error,
            })
        })
        .collect();
    let ready = resolved
        .into_iter()
        .map(|r| Resolved {
            target: rebase(r.target, export.path(), &state.repo),
            ..r
        })
        .collect();
    Ok(Landed {
        ready,
        unopened,
        absent,
        failed,
        listed: onlookers::listed(&expansion),
    })
}

/// Paths under the export, moved to the same place in the active worktree.
pub(super) fn rebase(mut target: ResolvedTarget, from: &Path, to: &Path) -> ResolvedTarget {
    let moved = |p: &Path| match p.strip_prefix(from) {
        Ok(rest) => to.join(rest),
        Err(_) => p.to_path_buf(),
    };
    for n in &mut target.on_demand {
        n.path = moved(&n.path);
    }
    for s in &mut target.skills {
        s.source = moved(&s.source);
    }
    target
}

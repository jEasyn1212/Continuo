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
    import_ops::{instances_at, portable},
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
            host::{AdapterHost, Answer, Newer, Stopped},
        },
        compose::{self, Composition, Unreadable},
        contract::{
            error::Code, paths::link_on_the_way, Fragment, Instance, Ownership, Receipt, RepoEntry,
            ResolvedTarget, TxLock,
        },
        effective::{self, standing::Standing, status::Unreachable, Ledger},
        effects::Slot,
        layout::single::{self, Expansion, Landing, Rules, Selection},
        library::{Library, Reviewed},
        secrets::sealed::{self, Opener},
        takeover::store::load_state,
        writer::Writer,
    },
    Result,
};
use serde_json::{json, Map, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::ErrorKind,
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
            .err("知识库目录里有没经过确认的改动，什么都没写")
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

/// Membership in the reviewed layout, including disabled or undetectable
/// agents. The checkout can lag behind that layout while a landing is paused.
pub(super) fn selected_ids(env: &ServiceEnv, lock: &TxLock) -> Result<(String, BTreeSet<String>)> {
    let (approved, back) = Approved::readable(env)?;
    let (head, expansion) = if let Some(back) = back {
        let state = &approved.active.state;
        let staging = trusted_staging(env, state);
        let entries = staging.approved_entries(&back.head)?;
        let export = staging.export(lock, &back.head)?;
        let library = Library::open(export.path())?;
        if library.repo_id() != state.repo_id {
            return Err(Code::RepoMismatch.err("那个提交是另一个知识库的"));
        }
        let view = library.reviewed(&entries)?;
        (back.head, approved.expansion(env, &view)?)
    } else {
        let expansion = approved.expansion(env, &approved.view()?)?;
        (approved.head, expansion)
    };
    Ok((head, expansion.landings.into_iter().map(|l| l.id).collect()))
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
            .ok_or_else(|| Code::NotFound.err("这一份不在这台电脑现在用的配置里"));
    }
    let ids: Vec<&str> = expansion.landings.iter().map(|l| l.id.as_str()).collect();
    match ids.as_slice() {
        [only] => Ok((*only).to_owned()),
        _ => Err(Code::InvalidParams
            .err("这套里有好几份配置，请指明是哪一份（target）")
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
        Status::Disabled => Err(Code::Blocked.err("这份配置在这台电脑上停用了，什么都没写")),
        other => Err(Code::Blocked
            .err("这份配置在这台电脑上还没准备好")
            .details(json!({"target": landing.id, "status": other}))),
    }
}

/// B1 composition of one landing without touching the machine (previews).
pub(super) fn compose_landing(
    env: &ServiceEnv,
    view: &Reviewed<'_>,
    expansion: &Expansion,
    id: &str,
) -> Result<Composition> {
    let landing = expansion
        .get(id)
        .ok_or_else(|| Code::NotFound.err("这一份不在这台电脑现在用的配置里"))?;
    compose::resolve_at(
        view,
        ready(landing)?,
        None,
        &expansion.vars,
        Some(env.home()),
    )
}

/// A landing ready to render on this machine.
pub(super) struct Resolved {
    pub instance: Instance,
    pub target: ResolvedTarget,
    /// Skills and notes it should have and does not: the library's version cannot be read.
    pub unreadable: Unreadable,
    /// Those of them this machine installed before the library's got that way, and the commit of
    /// the version it has ([`Resolved::keep`]). They are in `target`.
    pub kept: Kept,
    /// Nothing this machine approved stands here: the whole landing is about to be written.
    pub first: bool,
}

/// The commit of the version that stays, by entry.
pub(super) type Kept = BTreeMap<(Slot, String), String>;

impl Resolved {
    /// Leave the version of an unreadable entry where this machine installed one. What stands in
    /// the agent's directory of a landing nobody applied here, or that was given back, is not
    /// that version.
    pub fn keep(&mut self, ledger: &Ledger, given_back: bool) {
        let id = &self.target.id;
        let live = ledger.landings.get(id).filter(|live| {
            !given_back && ledger.started(id, &self.instance) && !live.moved_to(&self.instance)
        });
        let Some(live) = live else {
            self.first = true;
            return;
        };
        let mut chosen = effective::items(&self.target);
        for (key, item) in effective::items(&live.target) {
            let commit = live.commit_of(key.0, &key.1);
            if let (true, Some(commit)) = (self.waits(&key), commit) {
                self.kept.insert(key.clone(), commit.to_owned());
                chosen.insert(key, item);
            }
        }
        if !self.kept.is_empty() {
            let order = [self.target.clone(), live.target.clone()];
            self.target = effective::with_items(&self.target, &order, &chosen);
        }
    }

    /// Whether the library's version of this entry of an approved landing cannot be read. A note
    /// may be used in another way there by now.
    fn waits(&self, (slot, id): &(Slot, String)) -> bool {
        let is = |slot| self.unreadable.contains_key(&(slot, id.clone()));
        match slot {
            Slot::Always | Slot::OnDemand => is(Slot::Always) || is(Slot::OnDemand),
            _ => is(*slot),
        }
    }

    /// What was left out, for the person: what is wrong, and what the agent has meanwhile.
    pub fn left_out(&self) -> Vec<String> {
        let said = self.unreadable.iter().map(|((slot, id), one)| {
            let kept = |slot| self.kept.contains_key(&(slot, id.clone()));
            let then = match slot {
                Slot::Always | Slot::OnDemand if kept(Slot::Always) || kept(Slot::OnDemand) => {
                    "先用这台电脑上原来的旧版"
                }
                Slot::Always | Slot::OnDemand => "改好以后再写",
                _ => "agent 里现有的那份不动",
            };
            format!("{}；{then}", one.words(id))
        });
        said.collect()
    }

    /// Why this landing cannot be started: the text the agent has now would be replaced by one
    /// that lacks a note of it.
    pub fn incomplete(&self) -> Option<String> {
        let mut texts = self.unreadable.iter().filter(|(k, _)| k.0 == Slot::Always);
        let ((_, id), one) = texts.next().filter(|_| self.first)?;
        Some(compose::lacking(&one.words(id)))
    }
}

pub(super) fn resolve(
    env: &ServiceEnv,
    view: &Reviewed<'_>,
    expansion: &Expansion,
    id: &str,
) -> Result<Resolved> {
    resolve_among(env, view, expansion, id, &recorded(env)?, None)
}

fn recorded(env: &ServiceEnv) -> Result<Ownership> {
    Writer::new(env.paths()).ownership()
}

fn resolve_among(
    env: &ServiceEnv,
    view: &Reviewed<'_>,
    expansion: &Expansion,
    id: &str,
    owned: &Ownership,
    ledger: Option<&Ledger>,
) -> Result<Resolved> {
    let landing = expansion
        .get(id)
        .ok_or_else(|| Code::NotFound.err("这一份不在这台电脑现在用的配置里"))?;
    let mut target = ready(landing)?;
    root_open(env, id, &target.agent, &target.home, owned)?;
    checked(env, &target.home)?;
    let adapter = adapter::builtin(&target.agent)?;
    let instance = instances_at(env, adapter.as_ref(), &target.home)?
        .into_iter()
        .find(|i| i.native_profile == target.native_profile)
        .ok_or_else(|| nothing_at(env, id, &target.home))?;
    let host = env.adapters();
    let shadowed = host.shadowed(&instance)?;
    if !shadowed.is_empty() {
        let shown: Vec<String> = shadowed.iter().map(|p| portable(env.home(), p)).collect();
        return Err(Code::Blocked
            .err("这个 agent 会改读另一个文件，不读 Continuo 写的那份；移走或清空它以前，这份配置先不写入")
            .details(json!({"target": target.id, "shadowed_by": shown})));
    }
    skills_place(env, expansion, id, &instance, ledger)?;
    places_open(env, id, &instance, owned)?;
    target.install = host.skill_install(&instance, landing.requested_install)?;
    let composed = compose::resolve_at(view, target, None, &expansion.vars, Some(env.home()))?;
    Ok(Resolved {
        instance,
        target: composed.target,
        unreadable: composed.unreadable,
        kept: Kept::new(),
        first: false,
    })
}

/// Nothing of its agent is where landing `id` is: the directory is there without its
/// configuration, or it is not there now.
fn nothing_at(env: &ServiceEnv, id: &str, root: &Path) -> crate::Error {
    if env.adapters().root_away(root).is_none() {
        return Code::NotFound.err("这个目录里没有这个 agent 的配置");
    }
    let shown = portable(env.home(), root);
    Code::NotFound
        .err(format!(
            "目录 {shown} 现在不在，这份配置先不写入。移走了的，放回来；还没有的，先运行一次这个 agent，让它建好。然后同步一次就继续"
        ))
        .details(json!({ "target": id, "missing_directory": shown }))
}

/// The directory of a landing that is not there now, when that is what `e` says.
pub(super) fn missing_directory(e: &crate::Error) -> Option<&str> {
    e.details.as_ref()?.get("missing_directory")?.as_str()
}

/// Refuses a landing whose configuration root cannot be looked at: finding its agent there would
/// only say that it is not there. So does a root that is not there although this machine wrote
/// the landing: a disk may be away.
fn root_open(
    env: &ServiceEnv,
    id: &str,
    agent: &str,
    root: &Path,
    owned: &Ownership,
) -> Result<()> {
    let host = env.adapters();
    let mut way = host.root_obstacle(root);
    if way.is_none() && host.root_away(root).is_some() {
        let live = effective_ops::ledger(env)?;
        let here = live.landings.get(id).filter(|l| l.instance.home == root);
        let its = |f: &Fragment| f.sha256.is_some() && f.readers.iter().any(|r| r == id);
        if here.is_some() && owned.values().flatten().any(its) {
            way = host.root_away(root);
        }
    }
    match way {
        Some(o) => Err(host.barred(id, agent, &o)),
        None => Ok(()),
    }
}

/// Refuses a landing with a directory that cannot be read now, among those it writes in and those
/// it has something on record in.
fn places_open(env: &ServiceEnv, id: &str, instance: &Instance, owned: &Ownership) -> Result<()> {
    let host = env.adapters();
    match host.obstacles(id, instance, owned, &[])?.first() {
        Some(o) => Err(host.barred(id, &instance.agent, o)),
        None => Ok(()),
    }
}

/// Refuses a landing whose skills directory cannot be written now: it is a link that is not
/// accepted, it leads to a configuration root this layout does not write, or it is not where it
/// was when this machine approved the landing.
fn skills_place(
    env: &ServiceEnv,
    expansion: &Expansion,
    id: &str,
    instance: &Instance,
    ledger: Option<&Ledger>,
) -> Result<()> {
    let host = env.adapters();
    host.own_skills(instance, env.guard())?;
    let own;
    let ledger = match ledger {
        Some(l) => l,
        None => {
            own = effective_ops::ledger(env)?;
            &own
        }
    };
    if let Some(approved) = ledger.landings.get(id) {
        // Nobody has written it yet, or it was given back and not applied since: the person
        // starts it where it is now.
        let taken = load_state(env.paths())?;
        let standing = Standing::of(&ledger, &taken, id, &approved.instance);
        if ledger.started(id, &approved.instance) && standing != Standing::GivenBack {
            same_skills(env, id, &approved.instance, instance)?;
        }
    }
    let Some(home) = &instance.skills_home else {
        return Ok(());
    };
    let at = |l: &&Landing| l.target.as_ref().is_some_and(|t| &t.home == home);
    let mut there = (expansion.landings.iter())
        .filter(|l| l.agent == instance.agent)
        .filter(at);
    if there.any(|l| l.status == single::expand::Status::Ready) {
        return Ok(());
    }
    let shown = portable(env.home(), home);
    Err(Code::Blocked
        .err("这份配置用的是另一份配置的技能目录，那个目录在这里没有写入")
        .details(json!({
            "target": id,
            "path": portable(env.home(), &instance.home),
            "shares": shown,
            "reason": format!("它和 {shown} 共用技能目录，把那个也加进这套配置；停用了的话先启用"),
        })))
}

/// Refuses when the skills directory of landing `id` is no longer the one this machine approved:
/// its link leads elsewhere, or one of a link and a directory took the other's place. Nothing
/// follows it there, and nothing is removed where it was.
pub(super) fn same_skills(
    env: &ServiceEnv,
    id: &str,
    approved: &Instance,
    now: &Instance,
) -> Result<()> {
    let moved = (&approved.agent, &approved.home) != (&now.agent, &now.home);
    if moved || approved.skills_home == now.skills_home {
        return Ok(());
    }
    let shown = |i: &Instance| match &i.skills_home {
        Some(home) => format!("{} 里的技能目录", portable(env.home(), home)),
        None => "它自己的技能目录".to_owned(),
    };
    Err(Code::Blocked
        .err("这份配置的技能目录和确认时不是同一个了，先停在这里")
        .details(json!({
            "target": id,
            "path": portable(env.home(), &approved.home),
            "reason": format!(
                "它原来用的是{}，现在是{}。没有跟着改，原来那边的技能也没有动。改回原来的样子就会继续；要换成现在这样，先从这套配置中移除它，再加回来",
                shown(approved),
                shown(now),
            ),
        })))
}

/// Where the directory `e` refuses is, and why, for the person.
pub(super) fn unplaced(e: &crate::Error) -> Option<String> {
    let of = |name: &str| e.details.as_ref()?.get(name)?.as_str();
    Some(format!("{}：{}", of("path")?, of("reason")?))
}

/// [`unplaced`] of a landing that is left out.
pub(super) fn unreachable(landing: &Unopened) -> Option<Unreachable> {
    let of = |name: &str| landing.error.details.as_ref()?.get(name)?.as_str();
    Some(Unreachable {
        target: landing.target.id.clone(),
        agent: landing.target.agent.clone(),
        path: of("path")?.to_owned(),
        reason: of("reason")?.to_owned(),
        library: false,
    })
}

/// The same refusals for a landing that is written as it was approved, without looking for it
/// again.
pub(super) fn still_there(env: &ServiceEnv, id: &str, approved: &Instance) -> Result<()> {
    let owned = recorded(env)?;
    root_open(env, id, &approved.agent, &approved.home, &owned)?;
    let adapter = adapter::builtin(&approved.agent)?;
    let now = instances_at(env, adapter.as_ref(), &approved.home)?
        .into_iter()
        .find(|i| i.native_profile == approved.native_profile);
    match now {
        Some(now) => {
            env.adapters().own_skills(&now, env.guard())?;
            same_skills(env, id, approved, &now)?;
        }
        None => {}
    }
    places_open(env, id, approved, &owned)
}

/// For a rollback: a link that no longer leads where the earlier write went is for the person to
/// put back first, asking again changes nothing.
pub(super) fn led_away(env: &ServiceEnv, e: crate::Error) -> crate::Error {
    let link = e.details.as_ref().and_then(|d| d["path"].as_str());
    let (true, Some(link)) = (Code::PlanChanged.is(&e), link) else {
        return e;
    };
    Code::Blocked
        .err("那次写入时经过的链接现在指到别处了，什么都没写")
        .details(json!({
            "path": portable(env.home(), Path::new(link)),
            "reason": "那次写入时它指向另一个配置目录的技能目录，现在不是了；先改回原来的样子，再恢复",
        }))
}

/// For a rollback of `receipt` that `e` refuses: which directory it wrote in is a link now, if
/// one is.
pub(super) fn veiled(env: &ServiceEnv, receipt: &Receipt, e: crate::Error) -> crate::Error {
    let on_the_way = |path: &Path| link_on_the_way(env.home(), path).filter(|link| link != path);
    let paths = receipt.entries.iter().map(|entry| entry.path.as_path());
    let Some(link) = paths.filter_map(on_the_way).next() else {
        return e;
    };
    let shown = portable(env.home(), &link);
    let reason = "它现在是一个链接，那次写入时还是目录；Continuo 不顺着链接改";
    crate::Error {
        message: format!("不能恢复：{shown} {reason}。把原来的目录放回来，再恢复一次"),
        details: Some(json!({ "path": shown, "reason": reason })),
        ..e
    }
}

/// Why nothing is written for the agent of `instance` now, whatever version `instance` was
/// recorded with; `None` when it may be written, and when its whole directory is gone: that is
/// not about its version.
pub(super) fn stopped(env: &ServiceEnv, instance: &Instance) -> Option<Stopped> {
    env.adapters().stopped(&as_it_says(env, instance)?)
}

/// Its agent is written for, and is newer than what was tried.
pub(super) fn newer(env: &ServiceEnv, instance: &Instance) -> Option<Newer> {
    env.adapters().newer(&as_it_says(env, instance)?)
}

/// `instance` with the version its agent says now; `None` when its whole directory is gone.
fn as_it_says(env: &ServiceEnv, instance: &Instance) -> Option<Instance> {
    let mut now = instance.clone();
    match env.probes().ask(&instance.agent, env.guard()) {
        None => {}
        Some(Answer::Version(version)) => now.version = Some(version),
        Some(Answer::Unknown) if gone(&now.home) => return None,
        Some(Answer::Unknown | Answer::Silent(_)) => now.version = None,
    }
    Some(now)
}

/// Nothing is at `home`, and that is certain: the folder it was in can be read. Where that one is
/// missing too, a disk may just not be there.
fn gone(home: &Path) -> bool {
    let nothing = fs::symlink_metadata(home).is_err_and(|e| e.kind() == ErrorKind::NotFound);
    let readable = |dir: &Path| fs::read_dir(dir).is_ok_and(|mut all| all.all(|e| e.is_ok()));
    nothing && home.parent().is_some_and(readable)
}

/// Whether this machine can tell what the agent of an approved landing reads now. The ledger
/// keeps the version it was approved with; while the agent is gone or its version cannot be
/// told, nothing it had is taken away, also when the layout drops the landing. Where its whole
/// configuration root is not there, nothing of it reads anything: what was in there keeps its
/// record ([`retire::away`](crate::v2::adapter::planner::retire::away)).
pub(super) fn judged(env: &ServiceEnv, landing: &effective::Landing) -> bool {
    let approved = &landing.instance;
    let host = env.adapters();
    if host.root_obstacle(&approved.home).is_none() && host.root_away(&approved.home).is_some() {
        return stopped(env, approved).is_none();
    }
    let now = adapter::builtin(&approved.agent)
        .and_then(|adapter| instances_at(env, adapter.as_ref(), &approved.home));
    now.unwrap_or_default()
        .iter()
        .filter(|i| i.native_profile == approved.native_profile)
        .any(|i| {
            host.render(i, &landing.target)
                .is_ok_and(|r| !r.plan.blocked())
        })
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
        landing.ok_or_else(|| Code::NotFound.err("这一份不在这台电脑现在用的配置里"))?;
    target.install = env
        .adapters()
        .skill_install(instance, landing.requested_install)?;
    Ok(compose::resolve_at(view, target, None, &expansion.vars, Some(env.home()))?.target)
}

/// Every landing of the selected layout that resolves on this machine, and why the others do
/// not (for status views).
pub(super) fn resolve_all(
    env: &ServiceEnv,
    view: &Reviewed<'_>,
    expansion: &Expansion,
) -> (Vec<Resolved>, Vec<(String, crate::Error)>) {
    resolve_recorded(
        env,
        view,
        expansion,
        recorded(env).as_ref().map_err(Clone::clone),
        None,
    )
}

pub(super) fn resolve_recorded(
    env: &ServiceEnv,
    view: &Reviewed<'_>,
    expansion: &Expansion,
    owned: Result<&Ownership>,
    ledger: Option<&Ledger>,
) -> (Vec<Resolved>, Vec<(String, crate::Error)>) {
    let mut ok = Vec::new();
    let mut failed = Vec::new();
    for landing in &expansion.landings {
        let found = owned
            .as_ref()
            .map_err(Clone::clone)
            .and_then(|owned| resolve_among(env, view, expansion, &landing.id, owned, ledger));
        match found {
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
    /// Those left out because of a directory that cannot be read or written now
    /// ([`skills_place`], [`places_open`]).
    pub unplaced: Vec<Unopened>,
    /// Every landing the layout has that is not in `ready`, with its root when that is known:
    /// paused, agent missing, shadowed or unopened. Also those it no longer has whose agent
    /// cannot be judged now.
    pub absent: BTreeMap<String, Option<PathBuf>>,
    /// Those the layout no longer has whose agent has no version Continuo writes for now.
    pub stopped: BTreeMap<String, Stopped>,
    /// Those of `absent` that are neither `unopened` nor `unplaced`, with the reason.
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
        return Err(Code::RepoMismatch.err("那个提交是另一个知识库的"));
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
    let mut stopped = BTreeMap::new();
    for (id, landing) in &effective_ops::ledger(env)?.landings {
        if expansion.get(id).is_none() && !judged(env, landing) {
            absent.insert(id.clone(), Some(landing.instance.home.clone()));
            if let Some(why) = self::stopped(env, &landing.instance) {
                stopped.insert(id.clone(), why);
            }
        }
    }
    let (closed, failed): (Vec<_>, Vec<_>) = failed
        .into_iter()
        .partition(|(_, error)| sealed::refused(error));
    let (stray, failed): (Vec<_>, Vec<_>) = failed
        .into_iter()
        .partition(|(_, error)| unplaced(error).is_some());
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
    let left_out = |(id, error): (String, crate::Error)| {
        let target = expansion.get(&id)?.target.clone()?;
        Some(Unopened {
            instance: Instance {
                agent: target.agent.clone(),
                home: target.home.clone(),
                native_profile: target.native_profile.clone(),
                version: None,
                read_only: false,
                skills_home: None,
                skills_with: Vec::new(),
            },
            target,
            error,
        })
    };
    let unopened = closed.into_iter().filter_map(left_out).collect();
    let unplaced = stray.into_iter().filter_map(left_out).collect();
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
        unplaced,
        absent,
        stopped,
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

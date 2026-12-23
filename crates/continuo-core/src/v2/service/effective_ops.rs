//! C4 operations (D1): `sync.held`, `sync.decide`, `sync.undo_apply`, and the round `sync.run`
//! runs on the validated staging tip.
//!
//! Every call builds one `sync::Engine` over this machine's trusted state: the staging
//! repository, the writer, the built-in adapter host, the active worktree, `auto_apply` from
//! `local.toml`, and `Hooks` that resolve landings from the approved library only
//! (`targets::landings_at` on an isolated export of the commit). Confirmation goes through the
//! service pipeline: the engine's `ConfirmationBinding` is what the caller confirms, and the
//! engine checks the proof again under the lock before anything moves.
use super::{
    file_view::FileView,
    history_view::{version, History},
    leaving,
    repo_ops::{downcast, text},
    state::{active, trusted_staging, RepoState},
    targets, Ctx, Prepared, ServiceEnv, Tx,
};
use crate::{
    v2::{
        adapter::host::Stopped,
        contract::{
            api::KeptPackage, digest_json, error::Code, redact::redact, Changeset, Confirmation,
            ConfirmationBinding, Effects, Instance, ResolvedTarget, TxLock,
        },
        effective::{
            exec,
            status::{SourceStop, Status},
            Held, Landing, Ledger, Record,
        },
        effects::{AutoApply, EntryKey, Reason, Slot},
        git::publish::Staging,
        layout::single::Selection,
        sync::{self, Absent, Engine, Hooks, OneChange, With},
        takeover::store::{load_state, TakeoverState},
        writer::{SwitchReceipt, Writer},
    },
    Result,
};
use serde_json::{json, Value};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};

/// What C4 asks of the integrator, answered from this machine's approved state.
struct ServiceHooks<'a> {
    env: &'a ServiceEnv,
    lock: &'a TxLock,
    state: &'a RepoState,
    selection: Option<Selection>,
    local: Option<String>,
    /// Per commit already resolved, the landings an encrypted entry stopped and why.
    unopened: RefCell<BTreeMap<String, BTreeMap<String, String>>>,
    /// Per commit already resolved, the landings its layout has that are not rendered here.
    absent: RefCell<BTreeMap<String, Absent>>,
    /// Landings already resolved, by commit. Kept only while nothing is written (several undo
    /// previews in one call resolve the same commit).
    resolved: Option<RefCell<Resolved>>,
    /// Landings the person gave back, and the copies their links lead to since.
    takeover: TakeoverState,
}

type Resolved = BTreeMap<String, Vec<(Instance, ResolvedTarget)>>;

impl Hooks for ServiceHooks<'_> {
    fn landings(&self, commit: &str) -> Result<Vec<(Instance, ResolvedTarget)>> {
        let known = self.resolved.as_ref();
        if let Some(pairs) = known.and_then(|r| r.borrow().get(commit).cloned()) {
            return Ok(pairs);
        }
        let pairs = match &self.selection {
            // No layout selected yet: nothing lands on this machine.
            None => Vec::new(),
            Some(selection) => {
                let landed =
                    targets::landed_at(self.env, self.lock, self.state, selection, commit)?;
                self.unopened.borrow_mut().insert(
                    commit.to_owned(),
                    landed
                        .unopened
                        .into_iter()
                        .map(|u| (u.target.id, u.error.message))
                        .collect(),
                );
                self.absent
                    .borrow_mut()
                    .insert(commit.to_owned(), landed.absent);
                landed.ready
            }
        };
        if let Some(known) = known {
            known.borrow_mut().insert(commit.to_owned(), pairs.clone());
        }
        Ok(pairs)
    }

    fn unopened(&self, commit: &str) -> Result<BTreeMap<String, String>> {
        if !self.unopened.borrow().contains_key(commit) {
            self.landings(commit)?;
        }
        Ok(self
            .unopened
            .borrow()
            .get(commit)
            .cloned()
            .unwrap_or_default())
    }

    fn absent(&self, commit: &str) -> Result<Absent> {
        if !self.absent.borrow().contains_key(commit) {
            self.landings(commit)?;
        }
        Ok(self
            .absent
            .borrow()
            .get(commit)
            .cloned()
            .unwrap_or_default())
    }

    fn judged(&self, place: &Landing) -> bool {
        targets::judged(self.env, place)
    }

    fn stopped(&self, instance: &Instance) -> Option<Stopped> {
        targets::stopped(self.env, instance)
    }

    fn given_back(&self, target: &str, instance: &Instance) -> bool {
        self.takeover.given_back(target, instance).is_some()
    }

    fn first_by_hand(&self) -> bool {
        true
    }

    fn read_copies(&self) -> BTreeSet<PathBuf> {
        self.takeover.fixed_copies()
    }

    fn granted(&self, lock: &TxLock, target: &str, entry: &str, secret: &str) -> Result<bool> {
        sync::grants::granted(self.env, lock, target, entry, secret)
    }

    fn drivers(&self) -> Result<Vec<exec::MergeDriver>> {
        match &self.local {
            Some(text) => exec::merge_drivers(text),
            None => Ok(Vec::new()),
        }
    }
}

pub(super) fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Run `f` with the engine of this machine under `lock`.
pub(super) fn with_engine<T>(
    env: &ServiceEnv,
    lock: &TxLock,
    f: impl FnOnce(&Engine<'_>) -> Result<T>,
) -> Result<T> {
    engine(env, lock, None, f)
}

fn engine<T>(
    env: &ServiceEnv,
    lock: &TxLock,
    resolved: Option<RefCell<Resolved>>,
    f: impl FnOnce(&Engine<'_>) -> Result<T>,
) -> Result<T> {
    // A round may follow a slow remote under the same lock.
    crate::v2::secrets::grants::refresh();
    let active = active(env)?;
    let staging = trusted_staging(env, &active.state);
    let writer = Writer::new(env.paths());
    let host = env.adapters();
    let (selection, local) = match &active.local {
        Some(l) => (Some(l.selection.clone()), Some(l.text.clone())),
        None => (None, None),
    };
    let mode = match &local {
        Some(text) => AutoApply::from_local_toml(text)?,
        None => AutoApply::Text,
    };
    let hooks = ServiceHooks {
        env,
        lock,
        state: &active.state,
        selection,
        local,
        unopened: RefCell::default(),
        absent: RefCell::default(),
        resolved,
        takeover: load_state(env.paths())?,
    };
    let engine = Engine {
        lock,
        staging: &staging,
        writer: &writer,
        host: &host,
        worktree: &active.state.repo,
        mode,
        hooks: &hooks,
        now: now(),
    };
    f(&engine)
}

/// The service's lock during the second `prepare`, a short one of its own otherwise.
pub(super) fn locked<T>(ctx: &Ctx, f: impl FnOnce(&TxLock) -> Result<T>) -> Result<T> {
    match ctx.lock {
        Some(lock) => f(lock),
        None => {
            // A machine without a library has nothing to read; taking the lock would create
            // state for it.
            active(ctx.env)?;
            let own = ctx.env.lock()?;
            f(&own)
        }
    }
}

/// Even without selected landings, a round can safely advance a clean checkout.
pub(super) fn round(
    env: &ServiceEnv,
    lock: &TxLock,
    commit: &str,
    fetched_at: Option<u64>,
) -> Result<Value> {
    reported(env, lock, |e| e.round(commit, fetched_at))
}

/// The same round when only the layout of this machine changed ([`Engine::list`]).
pub(super) fn listed(env: &ServiceEnv, lock: &TxLock, commit: &str) -> Result<Value> {
    reported(env, lock, |e| e.list(commit))
}

/// A round's report. `held` is everything that waits on this machine, so each row says whether
/// it is `new`: not waiting before this round, or waiting for another version. `left` is what
/// landings that are gone left behind and nobody took away yet.
fn reported(
    env: &ServiceEnv,
    lock: &TxLock,
    run: impl FnOnce(&Engine) -> Result<sync::Report>,
) -> Result<Value> {
    // "Both sides stay paused" while a revert is unfinished: nobody knows yet whose the files
    // of that batch are.
    if let Some(open) = load_state(env.paths())?.revert_incomplete {
        return Err(Code::Blocked
            .err("退回未完成，先不自动写任何落点；请先把那一批退回完成")
            .details(json!({
                "batch_id": open.batch_id,
                "paths": open.paths,
                "next": "local.takeover_revert",
            })));
    }
    let before = ledger(env)?;
    let report = with_engine(env, lock, run).map_err(|cause| super::put_back(env, lock, cause))?;
    let mut out = serde_json::to_value(&report)?;
    for (row, h) in out["held"]
        .as_array_mut()
        .into_iter()
        .flatten()
        .zip(&report.held)
    {
        let same = before
            .held(&h.key)
            .is_some_and(|b| (&b.base, &b.candidate) == (&h.base, &h.candidate));
        row["item"] = json!(h.key.to_string());
        row["new"] = json!(!same);
    }
    let now = ledger(env)?;
    let stops = stops(env, &now);
    if !stops.is_empty() {
        out["stopped"] = json!(stops);
    }
    out["left"] = json!(leaving::summary(env, &now)?);
    // What was applied stays applied: without an answer the list is asked for again.
    let changes = with_engine(env, lock, |e| code_changes(e, &now, None));
    out["code_changes"] = json!(changes.ok());
    Ok(out)
}

/// How many files a list names; `total` counts all.
const FILES_NAMED: usize = 50;

/// What one change of library code stopped, as one question: `items` is what `sync.decide`
/// takes, all of them or some. `with` is [`Engine::accepted_with`], when it is known already.
fn code_changes(e: &Engine<'_>, ledger: &Ledger, with: Option<&With>) -> Result<Vec<Value>> {
    if ledger.held.iter().filter(|h| h.only_code).count() < 2 {
        return Ok(Vec::new());
    }
    let with = match with {
        Some(with) => with,
        None => &e.accepted_with(ledger)?,
    };
    e.one_change(ledger, with)?
        .iter()
        .map(|change| {
            let items = change
                .entries
                .keys()
                .map(|k| Ok(json!({"item": k.to_string(), "version": version(ledger, &with[k])?})))
                .collect::<Result<Vec<_>>>()?;
            let named = Named::new(change.entries.keys());
            let files = change.files(change.entries.keys());
            Ok(json!({
                "items": items,
                "connections": named.connections,
                "skills": named.skills,
                "targets": named.targets,
                "files": {
                    "total": files.len(),
                    "paths": files.iter().take(FILES_NAMED).collect::<Vec<_>>(),
                },
            }))
        })
        .collect()
}

/// The same for a caller without the engine, as far as `target` waits for it.
pub(super) fn code_changes_of(ctx: &Ctx, ledger: &Ledger, target: &str) -> Result<Vec<Value>> {
    let mut changes = locked(ctx, |lock| {
        with_engine(ctx.env, lock, |e| code_changes(e, ledger, None))
    })?;
    changes.retain(|c| {
        let targets = c["targets"].as_array();
        targets.is_some_and(|all| all.iter().any(|t| t == target))
    });
    Ok(changes)
}

/// What a set of entries is, for one sentence about all of them.
struct Named<'k> {
    connections: BTreeSet<&'k str>,
    skills: BTreeSet<&'k str>,
    targets: BTreeSet<&'k str>,
}

impl<'k> Named<'k> {
    fn new(keys: impl IntoIterator<Item = &'k EntryKey>) -> Self {
        let mut out = Self {
            connections: BTreeSet::new(),
            skills: BTreeSet::new(),
            targets: BTreeSet::new(),
        };
        for key in keys {
            let ids = match key.slot {
                Slot::Skill => &mut out.skills,
                _ => &mut out.connections,
            };
            ids.insert(&key.id);
            out.targets.insert(&key.target);
        }
        out
    }

    /// `连接 3 个、落点 7 个`
    fn count(&self) -> String {
        let all = [
            ("连接", &self.connections),
            ("技能", &self.skills),
            ("落点", &self.targets),
        ];
        let some = all.into_iter().filter(|(_, ids)| !ids.is_empty());
        some.map(|(what, ids)| format!("{what} {} 个", ids.len()))
            .collect::<Vec<_>>()
            .join("、")
    }
}

/// One line for each entry, with the landings it is in.
fn by_entry(keys: &BTreeSet<EntryKey>) -> Vec<String> {
    let mut all: BTreeMap<(Slot, &str), (&EntryKey, Vec<&str>)> = BTreeMap::new();
    for key in keys {
        let (_, targets) = all
            .entry((key.slot, &key.id))
            .or_insert_with(|| (key, Vec::new()));
        targets.push(&key.target);
    }
    all.values()
        .map(|(key, targets)| key.words_at(targets).trim_start().to_owned())
        .collect()
}

/// The landings that have entries waiting because of their agent, with what is wrong with it now
/// and what to do. One the agent of which is fine again is not listed: the next round goes on
/// with it.
fn stops(env: &ServiceEnv, ledger: &Ledger) -> Vec<Value> {
    let waits = |h: &&Held| h.reasons.iter().any(Reason::of_the_agent);
    let held = ledger.held.iter().filter(waits);
    let targets: BTreeSet<&str> = held.map(|h| h.key.target.as_str()).collect();
    let stopped = targets.into_iter().filter_map(|target| {
        let landing = ledger.landings.get(target)?;
        let mut row = json!(targets::stopped(env, &landing.instance)?);
        row["target"] = json!(target);
        Some(row)
    });
    stopped.collect()
}

/// `item` of `sync.decide`: the key as `sync.held` shows it, `target:slot:id`.
fn entry_key(item: &str) -> Result<EntryKey> {
    let mut parts = item.splitn(3, ':');
    let (Some(target), Some(slot), Some(id)) = (parts.next(), parts.next(), parts.next()) else {
        return Err(Code::InvalidParams.err("item must be target:slot:id as sync.held lists it"));
    };
    let slot = match slot {
        "always" => Slot::Always,
        "on_demand" => Slot::OnDemand,
        "skill" => Slot::Skill,
        "mcp" => Slot::Mcp,
        _ => return Err(Code::InvalidParams.err("unknown slot in item")),
    };
    Ok(EntryKey::new(target, slot, id))
}

/// The entries that go with `key`, as `item`s.
fn besides<'a>(key: &EntryKey, all: impl IntoIterator<Item = &'a EntryKey>) -> Vec<String> {
    all.into_iter()
        .filter(|k| *k != key)
        .map(EntryKey::to_string)
        .collect()
}

/// Records that carry `changes`; older ones have `null`.
const RECORDS_WITH_CHANGES: usize = 20;

fn record_view(r: &Record, changes: Option<Vec<FileView>>) -> Value {
    json!({
        "id": r.id,
        "kind": r.kind,
        "at": r.at,
        "commit": r.commit,
        "entries": r.changes.iter().map(|c| c.key.to_string()).collect::<Vec<_>>(),
        "files": r.files,
        "changes": changes,
        "undo": r.undo,
    })
}

/// `None` when a version is no longer in the history of this machine.
fn known<T>(result: Result<T>) -> Result<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(e) if Code::NotFound.is(&e) => Ok(None),
        Err(e) => Err(e),
    }
}

/// `sync.held`: frozen entries (approved version → latest candidate), pins left by undo,
/// recent apply records (newest first), source conflicts and the sync status this machine
/// keeps. The only listing that carries library text, which is why it needs admin.
pub(super) fn held(ctx: &Ctx, _: &Value) -> Result<Value> {
    locked(ctx, |lock| {
        with_engine(ctx.env, lock, |e| {
            let ledger = ledger(ctx.env)?;
            let mut records = e.records()?;
            records.reverse();
            let status = e.status()?;
            let mut history = History::new(e.staging, ctx.env.home(), e.worktree)?;

            // Files that differ, frozen entries first, then the newest records. Their text is
            // read in one go afterwards.
            let mut files = Vec::new();
            for h in &ledger.held {
                let moved = history.held(&ledger, h);
                files.push(known(moved.and_then(|m| history.differs(&m)))?);
            }
            for r in records.iter().take(RECORDS_WITH_CHANGES) {
                // Several targets move the same file: named once.
                let mut all = history.of_record(r)?.map(|moves| (moves, BTreeSet::new()));
                if let Some((moves, files)) = &mut all {
                    for m in moves {
                        files.extend(known(history.differs(m))?.unwrap_or_default());
                    }
                }
                files.push(all.map(|(_, files)| files.into_iter().collect()));
            }
            let shown: Vec<bool> = files.iter().map(Option::is_some).collect();
            let mut views = history
                .views(files.into_iter().flatten().collect())?
                .into_iter();
            let mut changes = shown
                .into_iter()
                .map(|shown| shown.then(|| views.next()).flatten());

            // `item` is what `sync.decide` takes, with `version` for what the person saw and
            // `with` for what accepting it accepts besides.
            let accepted = e.accepted_with(&ledger)?;
            let held = e
                .held()?
                .into_iter()
                .map(|h| {
                    let mut v = serde_json::to_value(&h)?;
                    v["item"] = json!(h.key.to_string());
                    let all = &accepted[&h.key];
                    v["version"] = json!(version(&ledger, all)?);
                    v["with"] = json!(besides(&h.key, all));
                    v["changes"] = json!(changes.next().flatten());
                    Ok(v)
                })
                .collect::<Result<Vec<_>>>()?;
            let records: Vec<Value> = records
                .iter()
                .map(|r| record_view(r, changes.next().flatten()))
                .collect();
            let conflicts = match current_stop(e.staging, &status)? {
                Some(stop) => history.conflicts(stop)?,
                None => Vec::new(),
            };
            Ok(json!({
                "held": held,
                "code_changes": code_changes(e, &ledger, Some(&accepted))?,
                "stopped": stops(ctx.env, &ledger),
                "conflicts": conflicts,
                "pins": e.pins()?.iter().map(|p| json!({
                    "item": p.key.to_string(),
                    "undone": p.undone,
                    "record": p.record,
                    "at": p.at,
                })).collect::<Vec<_>>(),
                "records": records,
                "summary": status.summary,
                "notices": status.notices,
            }))
        })
    })
}

/// The source conflict sync stopped at, while both tips are still the ones it was found on.
pub(super) fn current_stop<'a>(
    staging: &Staging,
    status: &'a Status,
) -> Result<Option<&'a SourceStop>> {
    let Some(stop) = &status.source else {
        return Ok(None);
    };
    let current = staging.head()?.as_ref() == Some(&stop.local)
        && staging.anchor()?.as_ref() == Some(&stop.remote);
    Ok(current.then_some(stop))
}

enum Verdict {
    Accept(sync::Prepared),
    Revoke,
    Defer,
}

struct Decision {
    /// What was named, and whether as `items`.
    keys: BTreeSet<EntryKey>,
    several: bool,
    verdict: Verdict,
}

/// What `sync.decide` is about: `item`, or `items` with a `version` each.
fn asked(params: &Value) -> Result<(BTreeMap<EntryKey, Option<&str>>, bool)> {
    let Some(rows) = params["items"].as_array() else {
        let key = entry_key(text(params, "item").unwrap_or_default())?;
        return Ok((BTreeMap::from([(key, text(params, "version"))]), false));
    };
    let mut keys = BTreeMap::new();
    for row in rows {
        let key = entry_key(text(row, "item").unwrap_or_default())?;
        if keys.insert(key, text(row, "version")).is_some() {
            return Err(Code::InvalidParams.err("items names an entry twice"));
        }
    }
    if keys.is_empty() || params.get("item").is_some() || params.get("version").is_some() {
        return Err(Code::InvalidParams
            .err("give either one item with its version, or items with a version in each"));
    }
    Ok((keys, true))
}

/// Several entries are one question only when one change of library code is all they wait for.
fn check_one_change(
    e: &Engine<'_>,
    ledger: &Ledger,
    with: &With,
    keys: &BTreeSet<EntryKey>,
) -> Result<OneChange> {
    let gone: Vec<String> = keys
        .iter()
        .filter(|k| ledger.held(k).is_none())
        .map(EntryKey::to_string)
        .collect();
    if !gone.is_empty() {
        return Err(Code::NotFound
            .err("these entries are not frozen; list them again")
            .details(json!({ "items": gone })));
    }
    let most = |c: &OneChange| keys.iter().filter(|k| c.entries.contains_key(k)).count();
    let change = e.one_change(ledger, with)?.into_iter().max_by_key(most);
    let outside = |k: &&EntryKey| change.as_ref().is_none_or(|c| !c.entries.contains_key(*k));
    let others: Vec<String> = keys
        .iter()
        .filter(outside)
        .map(EntryKey::to_string)
        .collect();
    match change {
        Some(change) if others.is_empty() => Ok(change),
        _ => Err(Code::InvalidParams
            .err("only entries that wait for nothing but the same change of library code can be decided at once")
            .details(json!({
                "items": others,
                "next": "decide these one by one with item; what goes together is in code_changes of sync.held",
            }))),
    }
}

fn check_plan(params: &Value, binding: &ConfirmationBinding) -> Result<()> {
    let digest = binding.digest()?;
    if text(params, "plan").is_some_and(|p| p != digest) {
        return Err(
            Code::PlanChanged.err("the frozen change moved since it was listed; list it again")
        );
    }
    Ok(())
}

pub(super) fn decide_prepare(ctx: &Ctx, params: &Value) -> Result<Prepared> {
    let (asked, several) = asked(params)?;
    let keys: BTreeSet<EntryKey> = asked.keys().cloned().collect();
    let decision = text(params, "decision").unwrap_or_default();
    let out = locked(ctx, |lock| {
        let ledger = ledger(ctx.env)?;
        with_engine(ctx.env, lock, |e| {
            let with = e.accepted_with(&ledger)?;
            // What the person looked at, before anyone is asked: the candidate may have been
            // replaced since, and the question would then be about something they never saw.
            for (key, seen) in &asked {
                let Some(seen) = seen else {
                    continue;
                };
                let now = with.get(key).map(|all| version(&ledger, all));
                if now.transpose()?.as_deref() != Some(*seen) {
                    return Err(Code::PlanChanged
                        .err("this frozen change is not the one that was listed; list it again")
                        .details(json!({ "item": key.to_string() })));
                }
            }
            // The same for one of them, so that a person may pick any part of a change.
            let change = match several && keys.len() > 1 {
                true => Some(check_one_change(e, &ledger, &with, &keys)?),
                false => None,
            };
            let named = |first: &str| -> Vec<String> {
                let Some(change) = &change else {
                    return Vec::new();
                };
                let files = change.files(&keys);
                vec![
                    format!(
                        "{first}：{}，共 {} 项",
                        Named::new(&keys).count(),
                        keys.len()
                    ),
                    format!("变了 {} 个文件：{}", files.len(), files.join("、")),
                ]
            };
            match decision {
                "accept" => {
                    let plan = e.prepare_decide(&keys.iter().cloned().collect::<Vec<_>>())?;
                    let mut summary = named("一次接受同一处代码改动");
                    summary.extend(plan.summary.iter().cloned());
                    if change.is_none() {
                        let accepted: BTreeSet<EntryKey> = keys
                            .iter()
                            .filter_map(|k| with.get(k))
                            .flatten()
                            .cloned()
                            .collect();
                        summary.extend(accepted_files(ctx, e, &ledger, &accepted)?);
                    }
                    Ok(Prepared {
                        binding: plan.confirmation_binding().clone(),
                        effects: plan.effects.clone(),
                        summary,
                        details: plan.details.clone(),
                        state: Box::new(Decision {
                            keys: keys.clone(),
                            several,
                            verdict: Verdict::Accept(plan),
                        }),
                    })
                }
                "revoke" | "defer" => {
                    let held = keys
                        .iter()
                        .map(|k| ledger.held(k))
                        .collect::<Option<Vec<_>>>()
                        .ok_or_else(|| Code::NotFound.err("this entry is not frozen"))?;
                    // Bound to the candidates shown: a newer arrival makes the decision stale.
                    let candidates: Vec<_> = held.iter().map(|h| &h.candidate).collect();
                    let states: Vec<_> = held
                        .iter()
                        .map(|h| (&h.base, &h.candidate, &h.commits))
                        .collect();
                    let binding = ConfirmationBinding::new(
                        "sync.decide",
                        keys.iter().map(EntryKey::to_string).collect(),
                        digest_json(&states)?,
                        decision,
                        digest_json(&(decision, &candidates))?,
                    );
                    let revoke = decision == "revoke";
                    let mut summary = match revoke {
                        true => {
                            named("不要同一处代码改动，这些都保持现在的版本，这份改动以后不再问")
                        }
                        false => named("同一处代码改动先不决定，继续用现在的版本"),
                    };
                    if change.is_some() {
                        summary.extend(by_entry(&keys));
                    } else if let Some(key) = keys.first() {
                        summary.push(match revoke {
                            true => format!(
                                "不要这次改动，{}保持现在的版本，这份改动以后不再问",
                                key.words()
                            ),
                            false => format!("{}先不决定，继续用现在的版本", key.words()),
                        });
                    }
                    Ok(Prepared {
                        binding,
                        effects: Effects::none(),
                        summary,
                        details: Vec::new(),
                        state: Box::new(Decision {
                            keys: keys.clone(),
                            several,
                            verdict: match revoke {
                                true => Verdict::Revoke,
                                false => Verdict::Defer,
                            },
                        }),
                    })
                }
                _ => Err(Code::InvalidParams.err("decision must be accept, defer or revoke")),
            }
        })
    })?;
    check_plan(params, &out.binding)?;
    Ok(out)
}

/// Files an acceptance brings in or takes away, for the person who confirms it.
fn accepted_files(
    ctx: &Ctx,
    e: &Engine<'_>,
    ledger: &Ledger,
    accepted: &BTreeSet<EntryKey>,
) -> Result<BTreeSet<String>> {
    let mut history = History::new(e.staging, ctx.env.home(), e.worktree)?;
    let mut lines = BTreeSet::new();
    for k in accepted {
        let Some(held) = ledger.held(k) else {
            continue;
        };
        let moved = history.held(ledger, held);
        let files = known(moved.and_then(|m| history.differs(&m)))?.unwrap_or_default();
        lines.extend(files.iter().map(|f| redact(&f.line())));
    }
    Ok(lines)
}

pub(super) fn decide_commit(
    ctx: &Ctx,
    tx: Tx,
    prepared: Prepared,
    confirmation: Option<Confirmation>,
) -> Result<Value> {
    let Decision {
        keys,
        several,
        verdict,
    } = downcast(prepared)?;
    let mut out = with_engine(ctx.env, &tx.lock, |e| match verdict {
        Verdict::Accept(p) => {
            let report = e.commit(p, confirmation.as_ref())?;
            let mut out = serde_json::to_value(&report)?;
            let besides = report.applied.iter().filter(|k| !keys.contains(k));
            out["with"] = json!(besides.map(EntryKey::to_string).collect::<Vec<_>>());
            Ok(out)
        }
        Verdict::Revoke => {
            e.revoke(&keys)?;
            Ok(json!({"decision": "revoke"}))
        }
        Verdict::Defer => Ok(json!({"decision": "defer"})),
    })?;
    let mut items = keys.iter().map(EntryKey::to_string);
    if several {
        out["items"] = items.collect();
    } else if out.get("decision").is_some() {
        out["item"] = json!(items.next());
    }
    Ok(out)
}

struct Undo(sync::Prepared);

pub(super) fn undo_prepare(ctx: &Ctx, params: &Value) -> Result<Prepared> {
    let repository = params["revert_repository"] == true;
    if repository {
        if !ctx.caller.can_confirm() {
            return Err(
                Code::NeedsLocalConfirmation.err("confirm the repository revert on this machine")
            );
        }
        super::repo_ops::sync_plan(ctx)?;
    }
    prepare_undo(ctx, text(params, "record").unwrap_or_default(), repository)
}

/// local.rollback always remains local.
pub(super) fn undo_record(ctx: &Ctx, record: &str) -> Result<Prepared> {
    prepare_undo(ctx, record, false)
}

fn prepare_undo(ctx: &Ctx, record: &str, repository: bool) -> Result<Prepared> {
    locked(ctx, |lock| {
        with_engine(ctx.env, lock, |e| {
            let p = if repository {
                e.prepare_revert(record)?
            } else {
                e.prepare_undo(record)?
            };
            Ok(Prepared {
                binding: p.confirmation_binding().clone(),
                effects: p.effects.clone(),
                summary: p.summary.clone(),
                details: p.details.clone(),
                state: Box::new(Undo(p)),
            })
        })
    })
}

/// What undoing one apply record on this machine would do.
pub(super) struct UndoPreview {
    pub binding: String,
    pub effects: Effects,
    pub native: Changeset,
    pub packages: Vec<KeptPackage>,
    pub manual_steps: Vec<String>,
}

/// Previews of `undo_record`, one result per record, without recovering or writing anything.
pub(super) fn undo_previews(ctx: &Ctx, records: &[String]) -> Result<Vec<Result<UndoPreview>>> {
    locked(ctx, |lock| {
        engine(ctx.env, lock, Some(RefCell::default()), |e| {
            Ok(records
                .iter()
                .map(|record| {
                    let p = e.preview_undo(record)?;
                    Ok(UndoPreview {
                        binding: p.binding.clone(),
                        effects: p.effects.clone(),
                        native: p.native().clone(),
                        packages: p.kept_packages().to_vec(),
                        manual_steps: p.manual_steps().to_vec(),
                    })
                })
                .collect())
        })
    })
}

/// Whether `prepared` is a C4 undo (`local.rollback` routes both kinds through one commit).
pub(super) fn is_undo(prepared: &Prepared) -> bool {
    prepared.state.is::<Undo>()
}

pub(super) fn undo_commit(
    ctx: &Ctx,
    tx: Tx,
    prepared: Prepared,
    confirmation: Option<Confirmation>,
) -> Result<Value> {
    let Undo(p) = downcast(prepared)?;
    with_engine(ctx.env, &tx.lock, |e| {
        Ok(serde_json::to_value(e.commit(p, confirmation.as_ref())?)?)
    })
}

/// Who wrote a writer receipt through a switch.
pub(super) enum SwitchOwner {
    /// A C4 round, decision or undo; the apply record (empty when the round recorded none).
    Round(String),
    /// A C5 takeover or its revert: only `local.takeover_revert` undoes it.
    Takeover,
}

/// The switch that wrote exactly that change set. `None` for receipts no switch wrote (an
/// ordinary `local.apply`, a reclaim, an encryption cleanup).
pub(super) fn record_of_receipt(env: &ServiceEnv, changeset: &str) -> Result<Option<SwitchOwner>> {
    let switches = Writer::new(env.paths()).switch_receipts()?;
    Ok(switch_owner(&switches, changeset))
}

/// [`record_of_receipt`] among switch receipts already loaded (oldest first).
pub(super) fn switch_owner(switches: &[SwitchReceipt], changeset: &str) -> Option<SwitchOwner> {
    let found = switches
        .iter()
        .rev()
        .find(|r| r.switch.changeset == changeset)?;
    Some(if found.switch.kind.starts_with("local.takeover") {
        SwitchOwner::Takeover
    } else {
        SwitchOwner::Round(found.switch.record.clone().unwrap_or_default())
    })
}

/// The live ledger, for interfaces that check what C4 holds (local.apply, local.plan).
pub(super) fn ledger(env: &ServiceEnv) -> Result<Ledger> {
    Ok(Ledger::load(env.paths(), &Writer::new(env.paths()))?.ledger)
}

enum Release {
    Pin(EntryKey),
    Summary,
    Notices,
    Disclosure,
}

pub(super) fn release_prepare(ctx: &Ctx, params: &Value) -> Result<Prepared> {
    locked(ctx, |lock| {
        with_engine(ctx.env, lock, |e| {
            let status = e.status()?;
            let (release, scope, before, summary, details) = if ctx.op.method == "sync.unpin" {
                let key = entry_key(text(params, "item").unwrap_or_default())?;
                let pin = e
                    .pins()?
                    .into_iter()
                    .find(|p| p.key == key)
                    .ok_or_else(|| Code::NotFound.err("this entry is not pinned"))?;
                let (name, words) = (key.to_string(), key.words());
                (
                    Release::Pin(key),
                    name.clone(),
                    digest_json(&(
                        &pin,
                        e.staging.head()?,
                        e.held()?.into_iter().find(|h| h.key == pin.key),
                    ))?,
                    vec![format!(
                        "{}恢复跟随知识库，下次同步时重新判断要不要先问你",
                        words
                    )],
                    Vec::new(),
                )
            } else {
                let kind = text(params, "kind").unwrap_or("notices");
                let (release, before, summary, details) = match kind {
                    "summary" => {
                        let s = status
                            .summary
                            .ok_or_else(|| Code::NotFound.err("no summary is pending"))?;
                        (
                            Release::Summary,
                            digest_json(&s)?,
                            vec![
                                format!(
                                    "看过离线期间的 {} 项改动，下次同步时重新判断要不要先问你",
                                    s.entries.len()
                                ),
                                format!("涉及：{}", s.entries.join("、")),
                            ],
                            vec![format!("改动所在的提交 {}", s.commit)],
                        )
                    }
                    "disclosure" => (
                        Release::Disclosure,
                        digest_json(&status.disclosed)?,
                        crate::v2::effects::AUTO_APPLY_DISCLOSURE
                            .map(str::to_owned)
                            .to_vec(),
                        Vec::new(),
                    ),
                    _ => (
                        Release::Notices,
                        digest_json(&status.notices)?,
                        vec![
                            format!("把 {} 条自动写入的通知标为已看", status.notices.len()),
                            format!(
                                "涉及：{}",
                                status
                                    .notices
                                    .iter()
                                    .flat_map(|notice| notice.entries.iter().map(String::as_str))
                                    .collect::<BTreeSet<_>>()
                                    .into_iter()
                                    .collect::<Vec<_>>()
                                    .join("、")
                            ),
                        ],
                        Vec::new(),
                    ),
                };
                (release, kind.to_owned(), before, summary, details)
            };
            let binding = ConfirmationBinding::new(
                ctx.op.method,
                vec![scope.clone()],
                before.clone(),
                &scope,
                digest_json(&(&scope, &before))?,
            );
            check_plan(params, &binding)?;
            Ok(Prepared {
                binding,
                effects: Effects::none(),
                summary,
                details,
                state: Box::new(release),
            })
        })
    })
}

pub(super) fn release_commit(
    ctx: &Ctx,
    tx: Tx,
    p: Prepared,
    _: Option<Confirmation>,
) -> Result<Value> {
    let scope = p.binding.target_version.clone();
    let release = downcast(p)?;
    with_engine(ctx.env, &tx.lock, |e| {
        match release {
            Release::Pin(key) => e.unpin(&key)?,
            Release::Summary => e.acknowledge_summary()?,
            Release::Notices => e.clear_notices()?,
            Release::Disclosure => e.acknowledge_disclosure()?,
        }
        Ok(json!({"method":ctx.op.method,"scope":scope}))
    })
}

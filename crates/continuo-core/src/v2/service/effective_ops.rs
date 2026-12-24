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
    leaving, onlookers,
    repo_ops::{downcast, text},
    state::{active, trusted_staging, RepoState, BEHIND},
    targets, Ctx, Prepared, ServiceEnv, Tx,
};
use crate::{
    v2::{
        adapter::{host::Stopped, onlookers::Onlooker},
        contract::{
            api::KeptPackage, digest_json, error::Code, redact::redact, Changeset, Confirmation,
            ConfirmationBinding, Effects, EntryKind, Instance, Ownership, ResolvedTarget, TxLock,
        },
        effective::{
            exec,
            standing::Standing,
            status::{SourceStop, Status},
            Held, Landing, Ledger, Record,
        },
        effects::{AutoApply, EntryKey, Reason, Slot},
        git::publish::Staging,
        layout::single::Selection,
        sync::{self, Absent, Engine, Hooks},
        takeover::{
            store::{load_state, TakeoverState},
            BatchRecord,
        },
        writer::{SwitchReceipt, Writer},
    },
    Error, Result,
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
    /// Per commit already resolved, the entries whose library version cannot be read.
    unreadable: RefCell<BTreeMap<String, sync::Unreadable>>,
    /// Per commit already resolved, the landings its layout has and the instances written here.
    listed: RefCell<BTreeMap<String, (BTreeMap<String, Instance>, Vec<(String, Instance)>)>>,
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
                let unplaced = landed.unplaced.into_iter().map(|u| {
                    let why = targets::unplaced(&u.error).unwrap_or(u.error.message);
                    (u.target.id, why)
                });
                let unopened = landed.unopened.into_iter();
                self.unopened.borrow_mut().insert(
                    commit.to_owned(),
                    unopened
                        .map(|u| (u.target.id, u.error.message))
                        .chain(unplaced)
                        .collect(),
                );
                self.absent
                    .borrow_mut()
                    .insert(commit.to_owned(), landed.absent);
                let unread = landed.ready.iter().flat_map(|r| {
                    r.unreadable.iter().map(|((slot, id), one)| {
                        let key = EntryKey::new(&r.target.id, *slot, id);
                        (key, (one.words(id), one.sha256.clone()))
                    })
                });
                self.unreadable
                    .borrow_mut()
                    .insert(commit.to_owned(), unread.collect());
                let ready = landed.ready.iter();
                let ready = ready.map(|r| (r.target.id.clone(), r.instance.clone()));
                self.listed
                    .borrow_mut()
                    .insert(commit.to_owned(), (landed.listed, ready.collect()));
                let ready = landed.ready.into_iter();
                ready.map(|r| (r.instance, r.target)).collect()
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

    fn unreadable(&self, commit: &str) -> Result<sync::Unreadable> {
        if !self.unreadable.borrow().contains_key(commit) {
            self.landings(commit)?;
        }
        let known = self.unreadable.borrow();
        Ok(known.get(commit).cloned().unwrap_or_default())
    }

    fn judged(&self, place: &Landing) -> bool {
        targets::judged(self.env, place)
    }

    fn stopped(&self, instance: &Instance) -> Option<Stopped> {
        targets::stopped(self.env, instance)
    }

    fn standing(&self, ledger: &Ledger, target: &str, instance: &Instance) -> Standing {
        Standing::of(ledger, &self.takeover, target, instance)
    }

    fn read_copies(&self) -> BTreeSet<PathBuf> {
        self.takeover.fixed_copies()
    }

    fn onlookers(
        &self,
        commit: Option<&str>,
        ledger: &Ledger,
        owned: &Ownership,
    ) -> Result<Vec<Onlooker>> {
        let (mut listed, ready) = match commit {
            None => Default::default(),
            Some(commit) => {
                if !self.listed.borrow().contains_key(commit) {
                    self.landings(commit)?;
                }
                let known = self.listed.borrow();
                known.get(commit).cloned().unwrap_or_default()
            }
        };
        let open = |(id, at): &&(String, Instance)| {
            self.standing(ledger, id, at) == Standing::Open && self.stopped(at).is_none()
        };
        let written: BTreeSet<String> = ready.iter().filter(open).map(|r| r.0.clone()).collect();
        listed.extend(ready);
        let places = onlookers::places(&listed, ledger, |id| written.contains(id));
        onlookers::onlookers(self.env, places, owned)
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
        unreadable: RefCell::default(),
        listed: RefCell::default(),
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

/// `e` with the place that really stops this machine, when it is refused because the library went
/// on and the round after that did not finish: syncing again would only stop there again.
pub(super) fn named(ctx: &Ctx, e: Error) -> Error {
    let behind = e.details.as_ref().filter(|d| d["reason"] == BEHIND);
    let Some(commit) = behind.and_then(|d| d["commit"].as_str()) else {
        return e;
    };
    let cause = locked(ctx, |lock| {
        with_engine(ctx.env, lock, |engine| Ok(engine.stopped_by(commit)))
    });
    let cause = match cause {
        Ok(Some(cause)) => cause,
        Err(cause) if !Code::Busy.is(&cause) => cause,
        _ => return e,
    };
    let place = cause.details.as_ref().and_then(|d| d["path"].as_str());
    let place = place.map(PathBuf::from).or_else(|| closed(ctx));
    let place = place.map(|path| path.display().to_string());
    let place = place.filter(|path| !cause.message.contains(path));
    let place = place.map_or_else(String::new, |path| format!("（{path}）"));
    Code::Blocked
        .err(format!(
            "知识库的新内容还没写完，卡在这一处：{}{place}。先处理它，再同步一次",
            cause.message
        ))
        .details(json!({
            "reason": BEHIND,
            "commit": commit,
            "cause": {"code": cause.code, "message": cause.message, "details": cause.details},
            "next": "deal with `cause`, then sync.run",
        }))
}

/// The directory of a landing here that cannot be looked into: the system's own error does not
/// say which one it is about.
fn closed(ctx: &Ctx) -> Option<PathBuf> {
    let ledger = ledger(ctx.env).ok()?;
    let homes = ledger.landings.into_values().map(|l| l.instance.home);
    let shut = |home: &PathBuf| match std::fs::read_dir(home) {
        Ok(_) => false,
        Err(e) => e.kind() != std::io::ErrorKind::NotFound,
    };
    homes.into_iter().find(shut)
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
    let ledger = ledger(env)?;
    let stops = stops(env, &ledger);
    if !stops.is_empty() {
        out["stopped"] = json!(stops);
    }
    out["left"] = json!(leaving::summary(env, &ledger)?);
    Ok(out)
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

/// For an entry whose version in the library cannot be read: `broken`, when that version got
/// there and whether somebody else than Continuo wrote it; and `kept`, when the version this
/// machine goes on with is from, `null` where it has none.
pub(super) fn versions(staging: &Staging, ledger: &Ledger, key: &EntryKey) -> Result<Value> {
    let id = &key.id;
    let paths = match key.slot.kind() {
        EntryKind::Note => vec![format!("notes/{id}.md")],
        kind => vec![format!("{}/{id}", kind.dir()), format!("vendor/{id}")],
    };
    let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
    let broken = match staging.head()? {
        Some(head) => staging.last_change(&head, &paths)?,
        None => None,
    };
    let landing = ledger.landings.get(&key.target);
    let at = |slot| landing.and_then(|l| l.commit_of(slot, &key.id));
    let commit = match key.slot {
        Slot::Always | Slot::OnDemand => at(Slot::Always).or_else(|| at(Slot::OnDemand)),
        slot => at(slot),
    };
    let kept = commit.map(|commit| -> Result<Value> {
        let made = known(staging.last_change(commit, &paths))?.flatten();
        // Rebuilt history may not have it any more; the version is held here all the same.
        Ok(made.map_or_else(|| json!({ "commit": commit }), |made| json!(made)))
    });
    let kept = kept.transpose()?;
    Ok(json!({ "broken": broken, "kept": kept }))
}

/// Add the fields of `more` to `row`.
pub(super) fn merge(row: &mut Value, more: Value) {
    if let (Some(row), Value::Object(more)) = (row.as_object_mut(), more) {
        row.extend(more);
    }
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
            let takeover = load_state(ctx.env.paths())?;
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
                    if h.reasons.contains(&Reason::Unreadable) {
                        merge(&mut v, versions(e.staging, &ledger, &h.key)?);
                    }
                    Ok(v)
                })
                .collect::<Result<Vec<_>>>()?;
            let records: Vec<Value> = records
                .iter()
                .map(|r| {
                    let mut row = record_view(r, changes.next().flatten());
                    if let Some(batch) = takeover_of(&takeover, &ledger, r) {
                        row["batch"] = json!(batch);
                    }
                    row
                })
                .collect();
            let conflicts = match current_stop(e.staging, &status)? {
                Some(stop) => history.conflicts(stop)?,
                None => Vec::new(),
            };
            Ok(json!({
                "held": held,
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

enum Decision {
    Accept(EntryKey, sync::Prepared),
    Revoke(EntryKey),
    Defer(EntryKey),
}

/// Service form of an engine plan: the engine's binding, effects and summary.
fn prepared(p: sync::Prepared, wrap: impl FnOnce(sync::Prepared) -> Decision) -> Prepared {
    Prepared {
        binding: p.confirmation_binding().clone(),
        effects: p.effects.clone(),
        summary: p.summary.clone(),
        details: p.details.clone(),
        state: Box::new(wrap(p)),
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
    let item = text(params, "item").unwrap_or_default();
    let key = entry_key(item)?;
    let decision = text(params, "decision").unwrap_or_default();
    let out = locked(ctx, |lock| {
        let ledger = ledger(ctx.env)?;
        with_engine(ctx.env, lock, |e| {
            let accepted = e.accepted_with(&ledger)?.remove(&key);
            // What the person looked at, before anyone is asked: the candidate may have been
            // replaced since, and the question would then be about something they never saw.
            if let Some(seen) = text(params, "version") {
                let now = accepted.as_ref().map(|all| version(&ledger, all));
                if now.transpose()?.as_deref() != Some(seen) {
                    return Err(Code::PlanChanged
                        .err("this frozen change is not the one that was listed; list it again"));
                }
            }
            match decision {
                "accept" => {
                    let plan = e.prepare_decide(std::slice::from_ref(&key))?;
                    let mut out = prepared(plan, |p| Decision::Accept(key.clone(), p));
                    let accepted = accepted.unwrap_or_default();
                    out.summary
                        .extend(accepted_files(ctx, e, &ledger, &accepted)?);
                    Ok(out)
                }
                "revoke" | "defer" => {
                    let held = e
                        .held()?
                        .into_iter()
                        .find(|h| h.key == key)
                        .ok_or_else(|| Code::NotFound.err("this entry is not frozen"))?;
                    // Bound to the candidate shown: a newer arrival makes the decision stale.
                    let binding = ConfirmationBinding::new(
                        "sync.decide",
                        vec![key.to_string()],
                        digest_json(&(&held.base, &held.candidate, &held.commits))?,
                        decision,
                        digest_json(&(decision, &held.candidate))?,
                    );
                    let summary = vec![if decision == "revoke" {
                        format!(
                            "不要这次改动，{}保持现在的版本，这份改动以后不再问",
                            key.words()
                        )
                    } else {
                        format!("{}先不决定，继续用现在的版本", key.words())
                    }];
                    Ok(Prepared {
                        binding,
                        effects: Effects::none(),
                        summary,
                        details: Vec::new(),
                        state: Box::new(if decision == "revoke" {
                            Decision::Revoke(key.clone())
                        } else {
                            Decision::Defer(key.clone())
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
    let decision: Decision = downcast(prepared)?;
    with_engine(ctx.env, &tx.lock, |e| match decision {
        Decision::Accept(key, p) => {
            let report = e.commit(p, confirmation.as_ref())?;
            let mut out = serde_json::to_value(&report)?;
            out["with"] = json!(besides(&key, &report.applied));
            Ok(out)
        }
        Decision::Revoke(key) => {
            e.revoke(&key)?;
            Ok(json!({"item": key.to_string(), "decision": "revoke"}))
        }
        Decision::Defer(key) => Ok(json!({"item": key.to_string(), "decision": "defer"})),
    })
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

/// The takeover that wrote apply record `r`. It moved files the record does not know about, so
/// it is given back as a whole batch. The record carries the name of its batch; one written
/// before it did is told by its time and commit.
fn takeover_of(state: &TakeoverState, ledger: &Ledger, r: &Record) -> Option<String> {
    let of = |b: &&BatchRecord| {
        b.batch_id == r.id
            || r.kind == crate::v2::effective::RecordKind::Confirmed
                && b.created_at == r.at
                && Some(&b.commit) == r.commit.as_ref()
                && ledger.record(&b.batch_id).is_none()
    };
    state.batches.iter().find(of).map(|b| b.batch_id.clone())
}

fn prepare_undo(ctx: &Ctx, record: &str, repository: bool) -> Result<Prepared> {
    let ledger = ledger(ctx.env)?;
    let state = load_state(ctx.env.paths())?;
    if let Some(batch) = ledger
        .record(record)
        .and_then(|r| takeover_of(&state, &ledger, r))
    {
        return Err(Code::Blocked
            .err("this was written by a takeover, which is given back as a whole")
            .details(json!({
                "reason": "takeover_record",
                "batch": batch,
                "next": "local.takeover_revert_preview for this batch, then local.takeover_revert",
            })));
    }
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
    let staging = trusted_staging(ctx.env, &active(ctx.env)?.state);
    let head = staging.head()?;
    let mut out = with_engine(ctx.env, &tx.lock, |e| {
        Ok(serde_json::to_value(e.commit(p, confirmation.as_ref())?)?)
    })?;
    // The library has a commit more: it is live here like any other edit of the library, or
    // nothing could be read until the next sync.
    if let Some(now) = staging.head()?.filter(|now| Some(now) != head.as_ref()) {
        out["apply"] = match round(ctx.env, &tx.lock, &now, None) {
            Ok(report) => report,
            Err(e) => json!({"error": e}),
        };
    }
    Ok(out)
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::v2::{effective::RecordKind, takeover::BatchStatus};

    /// An apply confirmed in the second of a takeover, from the same commit, is not part of it.
    #[test]
    fn an_apply_in_the_second_of_a_takeover_is_not_taken_for_it() {
        let batch = |id: &str| BatchRecord {
            batch_id: id.into(),
            layout: "default".into(),
            commit: "c1".into(),
            targets: vec!["codex".into()],
            status: BatchStatus::Active,
            created_at: 7,
            updated_at: 7,
            receipt_id: None,
            switch_id: None,
            backup_path: "backup.json".into(),
        };
        let record = |id: &str| Record {
            id: id.into(),
            kind: RecordKind::Confirmed,
            at: 7,
            commit: Some("c1".into()),
            changes: Vec::new(),
            files: Vec::new(),
            undo: None,
            left: Vec::new(),
            replaced: Vec::new(),
        };
        let state = TakeoverState {
            batches: vec![batch("t7")],
            ..TakeoverState::default()
        };
        let mut ledger = Ledger {
            records: vec![record("t7"), record("apply")],
            ..Ledger::default()
        };
        let of = |ledger: &Ledger, id: &str| takeover_of(&state, ledger, &record(id));
        assert_eq!(of(&ledger, "t7").as_deref(), Some("t7"));
        assert_eq!(of(&ledger, "apply"), None);
        // A takeover of before the record carried its name.
        ledger.records = vec![record("old")];
        assert_eq!(of(&ledger, "old").as_deref(), Some("t7"));
    }
}

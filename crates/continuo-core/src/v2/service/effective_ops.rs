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
    later::{self, Back},
    leaving, onlookers,
    repo_ops::{downcast, text},
    state::{active, shown, trusted_staging, RepoState, BEHIND},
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
            status::{LastError, SourceStop, Status, Unreachable},
            Held, Landing, Ledger, RecordIndex as Record,
        },
        effects::{AutoApply, EntryKey, Reason, Slot},
        git::publish::Staging,
        layout::single::{expand::Status as Bound, Selection},
        sync::{self, Absent, Engine, Hooks, OneChange, With},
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
    /// Those of them with a place that cannot be read or written.
    unreachable: RefCell<BTreeMap<String, Vec<Unreachable>>>,
    /// Per commit already resolved, the landings its layout has that are not rendered here.
    absent: RefCell<BTreeMap<String, Absent>>,
    /// Per commit already resolved, the entries whose library version cannot be read.
    unreadable: RefCell<BTreeMap<String, sync::Unreadable>>,
    /// Per commit already resolved, the landings its layout has and the instances written here.
    listed: RefCell<BTreeMap<String, (BTreeMap<String, Instance>, Vec<(String, Instance)>)>>,
    /// Per commit already resolved, the landings its layout dropped whose agent has no version
    /// Continuo writes for now.
    dropped: RefCell<BTreeMap<String, BTreeMap<String, Stopped>>>,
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
                let rows = landed.unplaced.iter().filter_map(targets::unreachable);
                self.unreachable
                    .borrow_mut()
                    .insert(commit.to_owned(), rows.collect());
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
                self.dropped
                    .borrow_mut()
                    .insert(commit.to_owned(), landed.stopped);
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

    fn unreachable(&self, commit: &str) -> Result<Vec<Unreachable>> {
        if !self.unreachable.borrow().contains_key(commit) {
            self.landings(commit)?;
        }
        let known = self.unreachable.borrow();
        Ok(known.get(commit).cloned().unwrap_or_default())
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

    fn dropped(&self, commit: &str) -> Result<BTreeMap<String, Stopped>> {
        if !self.dropped.borrow().contains_key(commit) {
            self.landings(commit)?;
        }
        Ok(self
            .dropped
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
        unreachable: RefCell::default(),
        absent: RefCell::default(),
        unreadable: RefCell::default(),
        listed: RefCell::default(),
        dropped: RefCell::default(),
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
    f(&engine).map_err(|e| super::at_home(env.home(), e))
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

/// The same for a person who asked for a sync just now ([`Engine::round_asked`]).
pub(super) fn round_asked(
    env: &ServiceEnv,
    lock: &TxLock,
    commit: &str,
    fetched_at: Option<u64>,
) -> Result<Value> {
    reported(env, lock, |e| e.round_asked(commit, fetched_at))
}

/// The same round when only the layout of this machine changed ([`Engine::list`]).
pub(super) fn listed(env: &ServiceEnv, lock: &TxLock, commit: &str) -> Result<Value> {
    reported(env, lock, |e| e.list(commit))
}

/// Bring the library checkout to `commit`, which an import just made. Where something this
/// machine approved would read other files there, that is a round's to list, and the checkout
/// stays as after any other change of the library.
pub(super) fn follow(env: &ServiceEnv, lock: &TxLock, commit: &str) -> Result<()> {
    let at_once = with_engine(env, lock, |e| {
        if e.may_follow(commit)? {
            return e.staging.checkout(lock, e.worktree, commit).map(Some);
        }
        // It was confirmed here. With the checkout behind it, that has to be on record.
        e.staging.note_reviewed(lock, commit).map(|_| None)
    })?;
    match at_once {
        Some(()) => Ok(()),
        None => listed(env, lock, commit).map(|_| ()),
    }
}

/// A round's report. `held` is everything that waits on this machine, so each row says whether
/// it is `new`: not waiting before this round, or waiting for another version. `left` is what
/// landings that are gone left behind and nobody took away yet.
fn reported(
    env: &ServiceEnv,
    lock: &TxLock,
    run: impl FnOnce(&Engine) -> Result<sync::Report>,
) -> Result<Value> {
    let out = report(env, lock, run);
    let kept = remember(env, lock, out.as_ref());
    out.and_then(|report| kept.map(|()| report))
}

/// What a round could not write, for `sync.status`: a round nobody waits for says it nowhere
/// else.
pub(super) fn remember(
    env: &ServiceEnv,
    lock: &TxLock,
    round: std::result::Result<&Value, &crate::Error>,
) -> Result<()> {
    let mut status = Status::load(env.paths())?;
    let at = now();
    let last = match round {
        Err(e) => Some(LastError {
            at,
            code: e.code.clone(),
            message: e.message.clone(),
            details: e.details.clone(),
            landings: Vec::new(),
        }),
        Ok(report) => {
            let rows = report["unreachable"].clone();
            let landings: Vec<Unreachable> = serde_json::from_value(rows).unwrap_or_default();
            (!landings.is_empty()).then(|| LastError {
                at,
                code: Code::Blocked.as_str().to_owned(),
                message: format!("这些配置这次没有更新，别的照常：{}", shown(&landings)),
                details: None,
                landings,
            })
        }
    };
    match status.remember(last) {
        true => status.save(lock),
        false => Ok(()),
    }
}

fn report(
    env: &ServiceEnv,
    lock: &TxLock,
    run: impl FnOnce(&Engine) -> Result<sync::Report>,
) -> Result<Value> {
    // "Both sides stay paused" while a revert is unfinished: nobody knows yet whose the files
    // of that batch are.
    if let Some(open) = load_state(env.paths())?.revert_incomplete {
        return Err(Code::Blocked
            .err("还原没完成，所有配置都先不自动写入。请先做完那批还原")
            .details(json!({
                "batch_id": open.batch_id,
                "paths": open.paths,
                "next": "local.takeover_revert",
            })));
    }
    let before = ledger(env)?;
    let failed = Status::load(env.paths())?.failure;
    let report = with_engine(env, lock, run).map_err(|cause| {
        let cause = super::put_back(env, lock, cause);
        // Not tried again by itself from now on: which file, why and what to do.
        let status = Status::load(env.paths()).ok();
        let stopped = status.filter(|s| s.failure != failed);
        stopped.and_then(|s| s.refusal(env.home())).unwrap_or(cause)
    })?;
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
/// takes, all of them or some; those of `together` only all at once, and one that waits for
/// something else as well has `more`. `with` is [`Engine::accepted_with`], when it is known.
fn code_changes(e: &Engine<'_>, ledger: &Ledger, with: Option<&With>) -> Result<Vec<Value>> {
    let any = |h: &&Held| h.only_code || h.loads;
    if ledger.held.iter().filter(any).count() < 2 {
        return Ok(Vec::new());
    }
    let with = match with {
        Some(with) => with,
        None => &e.accepted_with(ledger)?,
    };
    let whole = Engine::whole(ledger);
    e.one_change(ledger, with)?
        .iter()
        .map(|change| {
            let item = |k: &EntryKey| {
                let mut row = json!({"item": k.to_string(), "version": version(ledger, &with[k])?});
                if ledger.held(k).is_some_and(|h| !h.only_code) {
                    row["more"] = json!(true);
                }
                Ok(row)
            };
            let items = change.entries.keys().map(item);
            let items = items.collect::<Result<Vec<_>>>()?;
            let keys = change.entries.keys().collect();
            let mut row = about(&keys, items, &whole);
            row["files"] = files(change, keys);
            Ok(row)
        })
        .collect()
}

/// `items` for all of `keys`, and what they are. Of these, `whole` can only be decided at once.
fn about(keys: &BTreeSet<&EntryKey>, items: Vec<Value>, whole: &BTreeSet<EntryKey>) -> Value {
    let named = Named::new(keys.iter().copied());
    let one: Vec<_> = keys.iter().filter(|k| whole.contains(**k)).collect();
    let one: Vec<_> = one.iter().map(|k| k.to_string()).collect();
    let together: Vec<_> = Some(one).into_iter().filter(|all| all.len() > 1).collect();
    json!({
        "items": items,
        "together": together,
        "connections": named.connections,
        "skills": named.skills,
        "targets": named.targets,
    })
}

fn files(change: &OneChange, keys: BTreeSet<&EntryKey>) -> Value {
    let files = change.files(keys);
    json!({
        "total": files.len(),
        "paths": files.iter().take(FILES_NAMED).collect::<Vec<_>>(),
    })
}

/// Code the person refused or took back, one row for each time: `items` is what `sync.unpin`
/// takes to be asked again. The connections that load it from the checkout are in one row. With
/// `full` each item has its `version` and the row its `files`, which carry library text.
/// Without it this answers callers that may not read the library.
pub(super) fn declined(
    env: &ServiceEnv,
    state: &RepoState,
    ledger: &Ledger,
    full: bool,
) -> Result<Vec<Value>> {
    let (change, whole) = code_kept(env, state, ledger)?;
    let when = |k: &EntryKey| ledger.pin(k).map(|pin| (pin.at, &pin.record));
    let all = whole.iter().filter_map(when).min();
    let mut rows: BTreeMap<_, BTreeSet<&EntryKey>> = BTreeMap::new();
    for key in change.entries.keys() {
        let at = match whole.contains(key) {
            true => all,
            false => when(key),
        };
        rows.entry(at).or_default().insert(key);
    }
    let rows = rows
        .into_iter()
        .rev()
        .filter_map(|(at, keys)| Some((at?, keys)));
    rows.map(|((at, record), keys)| {
        let item = |k: &&EntryKey| {
            let mut row = json!({"item": k.to_string()});
            if let Some(pin) = ledger.pin(k).filter(|_| full) {
                row["version"] = json!(digest_json(pin)?);
            }
            Ok(row)
        };
        let items = keys.iter().map(item).collect::<Result<Vec<_>>>()?;
        let mut row = about(&keys, items, &whole);
        if full {
            row["files"] = files(&change, keys);
        }
        row["at"] = json!(at);
        row["by"] = json!(if record.is_empty() { "revoke" } else { "undo" });
        row["record"] = json!(Some(record).filter(|r| !r.is_empty()));
        Ok(row)
    })
    .collect()
}

fn code_kept(
    env: &ServiceEnv,
    state: &RepoState,
    ledger: &Ledger,
) -> Result<(OneChange, BTreeSet<EntryKey>)> {
    let staging = trusted_staging(env, state);
    sync::declined(&staging, &state.repo, env.home(), ledger)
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
            ("配置", &self.targets),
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

/// The agents a round of this machine asks about: those of what is live here, of what landings
/// left behind and of the selected layout. Read without the lock: one that is missing is only
/// not asked for this time, and nothing is written for it.
pub(super) fn agents(env: &ServiceEnv) -> BTreeSet<String> {
    let ledger = ledger(env).unwrap_or_default();
    let known = ledger.landings.into_values().chain(ledger.left);
    let mut all: BTreeSet<String> = known.map(|l| l.instance.agent).collect();
    let selected = || -> Result<Vec<String>> {
        let (approved, _) = targets::Approved::readable(env)?;
        let expansion = approved.expansion(env, &approved.view()?)?;
        let ready = (expansion.landings.into_iter()).filter(|l| l.status == Bound::Ready);
        Ok(ready.map(|l| l.agent).collect())
    };
    all.extend(selected().unwrap_or_default());
    all
}

/// The landings that have entries waiting because of their agent, with what is wrong with it now
/// and what to do. One the agent of which is fine again is not listed: the next round goes on
/// with it.
pub(super) fn stops(env: &ServiceEnv, ledger: &Ledger) -> Vec<Value> {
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
pub(super) fn entry_key(item: &str) -> Result<EntryKey> {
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
        "expired": r.expired,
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
                if r.expired {
                    files.push(None);
                    continue;
                }
                // Several targets move the same file: named once.
                let mut all = history
                    .of_record(ctx.env.paths(), r)?
                    .map(|moves| (moves, BTreeSet::new()));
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
                "code_changes": code_changes(e, &ledger, Some(&accepted))?,
                "declined": declined(ctx.env, &active(ctx.env)?.state, &ledger, true)?,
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

/// What `sync.decide` or `sync.unpin` is about: `item`, or `items` with a `version` each.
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

/// Some of the connections that load the same code from the checkout were named, and not all.
fn only_whole(
    missing: &BTreeSet<EntryKey>,
    whole: &BTreeSet<EntryKey>,
    version: impl Fn(&EntryKey) -> Result<Option<String>>,
    method: &str,
) -> crate::Error {
    let row = |k: &EntryKey| json!({"item": k.to_string(), "version": version(k).ok().flatten()});
    Code::InvalidParams
        .err("这些连接跑的是知识库目录里的同一份代码，只能一起决定；没有做任何改动")
        .details(json!({
            "missing": missing.iter().map(EntryKey::to_string).collect::<Vec<_>>(),
            "together": whole.iter().map(row).collect::<Vec<_>>(),
            "next": format!("send all of `together` as `items` of {method}"),
        }))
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
        return Err(Code::PlanChanged.err("列出来以后这个改动又变了，请刷新再决定"));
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
                        .err("列出来以后这个改动又变了，请刷新再决定")
                        .details(json!({ "item": key.to_string() })));
                }
            }
            // The same for one of them, so that a person may pick any part of a change.
            let change = match several && keys.len() > 1 {
                true => Some(check_one_change(e, &ledger, &with, &keys)?),
                false => None,
            };
            let missing = Engine::left_out(&ledger, &keys, (decision == "accept").then_some(&with));
            if !missing.is_empty() {
                let whole = Engine::whole(&ledger);
                let seen = |k: &EntryKey| with.get(k).map(|all| version(&ledger, all)).transpose();
                return Err(only_whole(&missing, &whole, seen, "sync.decide"));
            }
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
                    let mut accepted: BTreeSet<EntryKey> = keys
                        .iter()
                        .filter_map(|k| with.get(k))
                        .flatten()
                        .cloned()
                        .collect();
                    // What the first lines say already.
                    let known = |k: &EntryKey| ledger.held(k).is_some_and(|h| h.only_code);
                    accepted.retain(|k| change.is_none() || !known(k));
                    summary.extend(accepted_files(ctx, e, &ledger, &accepted)?);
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
                        .ok_or_else(|| Code::NotFound.err("这一条没有在等决定"))?;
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
                    let loads = |k: &&EntryKey| ledger.held(k).is_some_and(|h| h.loads);
                    let loads: BTreeSet<&EntryKey> = keys.iter().filter(loads).collect();
                    if !loads.is_empty() {
                        let at = e.staging.worktree_head(e.worktree)?.unwrap_or_default();
                        let at: String = at.chars().take(12).collect();
                        let away =
                            e.away(&ledger, &e.writer.ownership()?, loads.iter().copied())?;
                        // Nothing runs what is in a file that is not there.
                        let known = |k: &&EntryKey| away.iter().any(|a| a.keys.contains(*k));
                        summary.push(match loads.iter().all(known) {
                            true => format!("知识库目录不动，还是现在的代码（版本 {at}）"),
                            false => format!(
                                "知识库目录不动，从那里加载代码的连接继续跑现在的代码（版本 {at}）"
                            ),
                        });
                        summary.extend(away.iter().map(|a| {
                            format!(
                                "{} 的连接 {} 现在没在跑：它的文件现在不在（{}）。放回来以后，跑的也是这一版",
                                a.agent,
                                a.ids(),
                                a.file
                            )
                        }));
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
            return Err(Code::NeedsLocalConfirmation.err("撤回知识库里的提交要在这台电脑上确认"));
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
    let prepared = locked(ctx, |lock| {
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
    });
    prepared.map_err(|e| later::named(ctx, Back::Record(record), e))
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
    Pins {
        keys: BTreeSet<EntryKey>,
        /// Whether library code was refused with one of them: that is asked again at once.
        code: bool,
    },
    Summary,
    Notices,
    Disclosure,
}

pub(super) fn release_prepare(ctx: &Ctx, params: &Value) -> Result<Prepared> {
    locked(ctx, |lock| {
        with_engine(ctx.env, lock, |e| {
            let status = e.status()?;
            let (release, scope, before, summary, details) = if ctx.op.method == "sync.unpin" {
                let (asked, _) = asked(params)?;
                let keys: BTreeSet<EntryKey> = asked.keys().cloned().collect();
                let ledger = ledger(ctx.env)?;
                let mut pins = Vec::new();
                for (key, seen) in &asked {
                    let which = || json!({ "item": key.to_string() });
                    let pin = ledger.pin(key).ok_or_else(|| {
                        Code::NotFound.err("这一条没有停在旧版本").details(which())
                    })?;
                    if seen.is_some() && digest_json(pin)?.as_str() != seen.unwrap_or_default() {
                        return Err(Code::PlanChanged
                            .err("列出来以后这个决定又变了，请刷新再试")
                            .details(which()));
                    }
                    pins.push(pin);
                }
                let (change, whole) = code_kept(ctx.env, &active(ctx.env)?.state, &ledger)?;
                let missing: BTreeSet<_> = whole.difference(&keys).cloned().collect();
                if !missing.is_empty() && !whole.is_disjoint(&keys) {
                    let seen = |k: &EntryKey| ledger.pin(k).map(digest_json).transpose();
                    return Err(only_whole(&missing, &whole, seen, ctx.op.method));
                }
                let names: Vec<String> = keys.iter().map(EntryKey::to_string).collect();
                let held: Vec<_> = e.held()?;
                let held: Vec<_> = held.iter().filter(|h| keys.contains(&h.key)).collect();
                let code = keys.iter().any(|k| change.entries.contains_key(k));
                let mut summary = match code {
                    true => vec![
                        "重新决定要不要知识库里现在的代码；决定之前，这些都保持现在的版本"
                            .to_owned(),
                    ],
                    false => Vec::new(),
                };
                summary.extend(by_entry(&keys).into_iter().map(|words| match code {
                    true => words,
                    false => {
                        format!("{words}重新跟着库里的内容更新，下次同步时重新判断要不要先问你")
                    }
                }));
                (
                    Release::Pins { keys, code },
                    names.join(" "),
                    digest_json(&(&pins, e.staging.head()?, &held))?,
                    summary,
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
    if let Release::Pins { keys, code } = &release {
        with_engine(ctx.env, &tx.lock, |e| e.unpin(keys))?;
        // It is released whatever comes of this: without an answer the next round asks.
        let asked = match ledger(ctx.env)?.applied.filter(|_| *code) {
            Some(commit) => listed(ctx.env, &tx.lock, &commit).ok(),
            None => None,
        };
        return Ok(json!({
            "method": ctx.op.method,
            "scope": scope,
            "items": keys.iter().map(EntryKey::to_string).collect::<Vec<_>>(),
            "code_changes": asked.map(|report| report["code_changes"].clone()),
        }));
    }
    with_engine(ctx.env, &tx.lock, |e| {
        match release {
            Release::Pins { .. } => {}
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
        let record = |id: &str| {
            Record::from(crate::v2::effective::Record {
                id: id.into(),
                kind: RecordKind::Confirmed,
                at: 7,
                commit: Some("c1".into()),
                changes: Vec::new(),
                files: Vec::new(),
                undo: None,
                left: Vec::new(),
                order: BTreeMap::new(),
                replaced: Vec::new(),
            })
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

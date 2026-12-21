//! C4 operations (D1): `sync.held`, `sync.decide`, `sync.undo_apply`, and the round `sync.run`
//! runs after it publishes.
//!
//! Every call builds one `sync::Engine` over this machine's trusted state: the staging
//! repository, the writer, the built-in adapter host, the active worktree, `auto_apply` from
//! `local.toml`, and `Hooks` that resolve landings from the approved library only
//! (`targets::landings_at` on an isolated export of the commit). Confirmation goes through the
//! service pipeline: the engine's `ConfirmationBinding` is what the caller confirms, and the
//! engine checks the proof again under the lock before anything moves.
use super::{
    repo_ops::{downcast, text},
    state::{active, trusted_staging, RepoState},
    targets, Ctx, Prepared, ServiceEnv, Tx,
};
use crate::{
    v2::{
        adapter::host::AdapterHost,
        contract::{
            digest_json, error::Code, Confirmation, ConfirmationBinding, Effects, Instance,
            ResolvedTarget, TxLock,
        },
        effective::{exec, Ledger, Record},
        effects::{AutoApply, EntryKey, Slot},
        layout::single::Selection,
        sync::{self, Engine, Hooks},
        writer::Writer,
    },
    Result,
};
use serde_json::{json, Value};

/// What C4 asks of the integrator, answered from this machine's approved state.
struct ServiceHooks<'a> {
    env: &'a ServiceEnv,
    lock: &'a TxLock,
    state: &'a RepoState,
    selection: Option<Selection>,
    local: Option<String>,
}

impl Hooks for ServiceHooks<'_> {
    fn landings(&self, commit: &str) -> Result<Vec<(Instance, ResolvedTarget)>> {
        match &self.selection {
            // No layout selected yet: nothing lands on this machine.
            None => Ok(Vec::new()),
            Some(selection) => {
                targets::landings_at(self.env, self.lock, self.state, selection, commit)
            }
        }
    }

    fn granted(&self, lock: &TxLock, target: &str, secret: &str) -> Result<bool> {
        sync::grants::granted(self.env, lock, target, secret)
    }

    fn drivers(&self) -> Result<Vec<exec::MergeDriver>> {
        match &self.local {
            Some(text) => exec::merge_drivers(text),
            None => Ok(Vec::new()),
        }
    }
}

fn now() -> u64 {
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
    let active = active(env)?;
    let staging = trusted_staging(env, &active.state);
    let writer = Writer::new(env.paths());
    let host = AdapterHost::new(env.home());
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
fn locked<T>(ctx: &Ctx, f: impl FnOnce(&TxLock) -> Result<T>) -> Result<T> {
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

/// One round over `commit` (what `sync.run` does after it publishes). Machines without a
/// selected layout have nothing to apply.
pub(super) fn round(env: &ServiceEnv, lock: &TxLock, commit: &str) -> Result<Option<Value>> {
    if active(env)?.local.is_none() {
        return Ok(None);
    }
    let report = with_engine(env, lock, |e| e.round(commit, None))?;
    Ok(Some(serde_json::to_value(report)?))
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

fn record_view(r: &Record) -> Value {
    json!({
        "id": r.id,
        "kind": r.kind,
        "at": r.at,
        "commit": r.commit,
        "entries": r.changes.iter().map(|c| c.key.to_string()).collect::<Vec<_>>(),
        "files": r.files,
        "undo": r.undo,
    })
}

/// `sync.held`: frozen entries (approved version → latest candidate), pins left by undo,
/// recent apply records (newest first) and the sync status this machine keeps.
pub(super) fn held(ctx: &Ctx, _: &Value) -> Result<Value> {
    locked(ctx, |lock| {
        with_engine(ctx.env, lock, |e| {
            let mut records = e.records()?;
            records.reverse();
            let status = e.status()?;
            // `item` is what `sync.decide` takes.
            let held = e
                .held()?
                .into_iter()
                .map(|h| {
                    let mut v = serde_json::to_value(&h)?;
                    v["item"] = json!(h.key.to_string());
                    Ok(v)
                })
                .collect::<Result<Vec<_>>>()?;
            Ok(json!({
                "held": held,
                "pins": e.pins()?.iter().map(|p| json!({
                    "item": p.key.to_string(),
                    "undone": p.undone,
                    "record": p.record,
                    "at": p.at,
                })).collect::<Vec<_>>(),
                "records": records.iter().map(record_view).collect::<Vec<_>>(),
                "summary": status.summary,
                "notices": status.notices,
            }))
        })
    })
}

enum Decision {
    Accept(sync::Prepared),
    Revoke(EntryKey),
    Defer(EntryKey),
}

/// Service form of an engine plan: the engine's binding, effects and summary.
fn prepared(p: sync::Prepared, wrap: impl FnOnce(sync::Prepared) -> Decision) -> Prepared {
    Prepared {
        binding: p.confirmation_binding().clone(),
        effects: p.effects.clone(),
        summary: p.summary.clone(),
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
        with_engine(ctx.env, lock, |e| match decision {
            "accept" => Ok(prepared(
                e.prepare_decide(std::slice::from_ref(&key))?,
                Decision::Accept,
            )),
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
                    format!("keep the approved version of {key}; do not offer this candidate again")
                } else {
                    format!("leave {key} frozen for now")
                }];
                Ok(Prepared {
                    binding,
                    effects: Effects::none(),
                    summary,
                    state: Box::new(if decision == "revoke" {
                        Decision::Revoke(key.clone())
                    } else {
                        Decision::Defer(key.clone())
                    }),
                })
            }
            _ => Err(Code::InvalidParams.err("decision must be accept, defer or revoke")),
        })
    })?;
    check_plan(params, &out.binding)?;
    Ok(out)
}

pub(super) fn decide_commit(
    ctx: &Ctx,
    tx: Tx,
    prepared: Prepared,
    confirmation: Option<Confirmation>,
) -> Result<Value> {
    let decision: Decision = downcast(prepared)?;
    with_engine(ctx.env, &tx.lock, |e| match decision {
        Decision::Accept(p) => Ok(serde_json::to_value(e.commit(p, confirmation.as_ref())?)?),
        Decision::Revoke(key) => {
            e.revoke(&key)?;
            Ok(json!({"item": key.to_string(), "decision": "revoke"}))
        }
        Decision::Defer(key) => Ok(json!({"item": key.to_string(), "decision": "defer"})),
    })
}

struct Undo(sync::Prepared);

pub(super) fn undo_prepare(ctx: &Ctx, params: &Value) -> Result<Prepared> {
    if params.get("revert_repository").and_then(Value::as_bool) == Some(true) {
        return Err(Code::Blocked
            .err("undoing in the repository (a revert commit) is not available yet; undo on this machine only")
            .details(json!({"revert_repository": true})));
    }
    let record = text(params, "record").unwrap_or_default().to_owned();
    undo_record(ctx, &record)
}

/// `sync.undo_apply` of one record; also where `local.rollback` sends a C4 round's receipt.
pub(super) fn undo_record(ctx: &Ctx, record: &str) -> Result<Prepared> {
    locked(ctx, |lock| {
        with_engine(ctx.env, lock, |e| {
            let p = e.prepare_undo(record)?;
            Ok(Prepared {
                binding: p.confirmation_binding().clone(),
                effects: p.effects.clone(),
                summary: p.summary.clone(),
                state: Box::new(Undo(p)),
            })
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
    let writer = Writer::new(env.paths());
    Ok(writer
        .switch_receipts()?
        .into_iter()
        .rev()
        .find(|r| r.switch.changeset == changeset)
        .map(|r| {
            if r.switch.kind.starts_with("local.takeover") {
                SwitchOwner::Takeover
            } else {
                SwitchOwner::Round(r.switch.record.unwrap_or_default())
            }
        }))
}

/// The live ledger, for interfaces that check what C4 holds (local.apply, local.plan).
pub(super) fn ledger(env: &ServiceEnv) -> Result<Ledger> {
    Ok(Ledger::load(env.paths(), &Writer::new(env.paths()))?.ledger)
}

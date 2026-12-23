//! `local.status`, `local.reclaim_preview` and `local.reclaim` (B8 drift, wired by D1).
//!
//! Drift compares, per managed fragment, the receipt's base, the current native bytes and
//! what the approved library renders now. Only digests and provenance leave the service.
//! `local.reclaim` is `Confirm::Always`: the request's action chooses a preview and never
//! authorizes it; the person confirms the exact binding on this machine, and `commit` rebuilds
//! the operation under the lock and refuses when it changed.
use super::{
    effective_ops, native_ops,
    repo_ops::{downcast, text},
    state::{expand_path, trusted_staging, Active},
    targets::{self, Approved, Live},
    Ctx, Prepared, Tx,
};
use crate::{
    v2::{
        adapter::host::AdapterHost,
        contract::{error::Code, Confirmation, Instance, ResolvedTarget, TxLock},
        diff::Differ,
        drift::{Action, Drift, Review},
        effective::Ledger,
        secrets::sealed::Confidential,
        takeover::store::load_state,
        writer::Writer,
    },
    Result,
};
use serde_json::{json, Value};
use std::collections::BTreeMap;

/// Everything a `Drift` borrows, owned in one place.
struct Inputs {
    active: Active,
    host: AdapterHost,
    writer: Writer,
    pairs: Vec<(Instance, ResolvedTarget)>,
    unavailable: Vec<Value>,
    /// By landing, the skills left out because the library's version cannot be read.
    unreadable: BTreeMap<String, Vec<Value>>,
    /// While C4 holds the active worktree back, the entries it waits on: the fragments are
    /// judged against what this machine has live, the effective ledger's landings (review B N2).
    held_back: Option<Vec<String>>,
}

impl Inputs {
    fn load(ctx: &Ctx) -> Result<Self> {
        let host = ctx.env.adapters();
        let writer = Writer::new(ctx.env.paths());
        if let Some(live) = Live::load(ctx.env)? {
            return Ok(Self {
                held_back: Some(live.back.ledger.waiting(None)),
                unreadable: BTreeMap::new(),
                active: live.active,
                host,
                writer,
                pairs: live.pairs,
                unavailable: Vec::new(),
            });
        }
        let approved = Approved::load(ctx.env)?;
        let (pairs, unreadable, unavailable) = {
            let view = approved.opened(ctx.env)?;
            let expansion = approved.expansion(ctx.env, &view)?;
            let (mut resolved, failed) = targets::resolve_all(ctx.env, &view, &expansion);
            let ledger = effective_ops::ledger(ctx.env)?;
            let taken = load_state(ctx.env.paths())?;
            for r in &mut resolved {
                let given_back = taken.given_back(&r.target.id, &r.instance).is_some();
                r.keep(&ledger, given_back);
            }
            let unreadable = resolved.iter().filter(|r| !r.unreadable.is_empty());
            let unreadable = unreadable.map(|r| {
                let skills = r.unreadable.iter();
                let skills = skills.map(|(id, s)| json!({"id": id, "why": s.words(id)}));
                (r.target.id.clone(), skills.collect())
            });
            let unreadable = unreadable.collect();
            (
                resolved
                    .into_iter()
                    .map(|r| (r.instance, r.target))
                    .collect::<Vec<_>>(),
                unreadable,
                failed
                    .into_iter()
                    .map(|(id, e)| json!({"target": id, "error": {"code": e.code, "message": e.message, "details": e.details}}))
                    .collect::<Vec<_>>(),
            )
        };
        Ok(Self {
            active: approved.active,
            host,
            writer,
            pairs,
            unreadable,
            unavailable,
            held_back: None,
        })
    }

    /// Every landing at the versions this machine approved, whatever the library has by now.
    fn as_approved(self, ctx: &Ctx, ledger: &Ledger) -> Result<Self> {
        Ok(Self {
            pairs: ledger.rendered(ctx.env.paths())?,
            ..self
        })
    }

    fn with<T>(
        &self,
        ctx: &Ctx,
        lock: &TxLock,
        call: impl FnOnce(&Drift<'_>) -> Result<T>,
    ) -> Result<T> {
        let staging = trusted_staging(ctx.env, &self.active.state);
        let drift = Drift {
            host: &self.host,
            writer: &self.writer,
            staging: &staging,
            targets: &self.pairs,
            lock,
        };
        call(&drift)
    }
}

/// Per-target state of the selected layout: each managed fragment's status, candidates and the
/// actions that would resolve it. Reads the receipts under the service's lock.
pub(super) fn status(ctx: &Ctx, _: &Value) -> Result<Value> {
    let inputs = Inputs::load(ctx)?;
    let lock = ctx
        .lock
        .ok_or_else(|| Code::Internal.err("local.status reads under the service's lock"))?;
    let ledger = effective_ops::ledger(ctx.env)?;
    let given_back = load_state(ctx.env.paths())?;
    let mut rows = Vec::new();
    for (instance, target) in &inputs.pairs {
        let mut reviews = inputs.with(ctx, lock, |d| d.inspect(&target.id))?;
        // The library's version of a waiting entry is decided elsewhere; `requested` only
        // restores the approved one.
        for review in &mut reviews {
            if !review.actions.is_empty() && !waiting(&ledger, review).is_empty() {
                review.actions = vec![Action::Restore];
            }
        }
        let mut row = json!({"target": target.id, "agent": target.agent, "regions": reviews});
        if let Some(g) = given_back.given_back(&target.id, instance) {
            row["given_back"] = json!({"batch_id": g.batch_id, "at": g.at});
        } else if !ledger.started(&target.id, instance) {
            row["not_started"] = json!(true);
        }
        if let Some(skills) = inputs.unreadable.get(&target.id) {
            row["unreadable"] = json!(skills);
        }
        rows.push(row);
    }
    let mut out = json!({"targets": rows, "unavailable": inputs.unavailable});
    // Files that hold encrypted content and that another program opened to other users again.
    // This is not a hand edit: the next write makes them private.
    let staging = trusted_staging(ctx.env, &inputs.active.state);
    let exposed = Confidential::load(&staging).exposed(&inputs.writer.ownership()?);
    if !exposed.is_empty() {
        out["readable_by_others"] = json!({
            "paths": exposed,
            "next": "these files hold encrypted content; the next local.apply makes them readable by their owner only again",
        });
    }
    if let Some(items) = &inputs.held_back {
        out["held_back"] = json!({
            "items": items,
            "next": "the active library stays at the version this machine approved until these are decided with sync.held and sync.decide; every other entry is shown as it is live",
        });
    }
    // C5: the live takeover batch, an unfinished revert and legacy write-back. A sync records
    // write-back; this only looks.
    if let Some(report) = super::takeover_ops::status(ctx.env, lock)? {
        out["takeover"] = report;
    }
    Ok(out)
}

struct ReclaimPlan {
    review: Review,
    action: Action,
    /// See [`Inputs::as_approved`].
    approved: bool,
}

fn action(params: &Value) -> Result<Option<Action>> {
    match text(params, "action") {
        None => Ok(None),
        Some("reclaim") => Ok(Some(Action::Reclaim)),
        Some("restore") => Ok(Some(Action::Restore)),
        Some("unmanage") => Ok(Some(Action::Unmanage)),
        _ => Err(Code::InvalidParams.err("action must be reclaim, restore or unmanage")),
    }
}

/// The one review the request addresses: target, native path and, when the file holds several
/// managed fragments, the locator. Ambiguity is refused, never guessed.
fn addressed(ctx: &Ctx, drift: &Drift<'_>, params: &Value) -> Result<Review> {
    let target =
        text(params, "target").ok_or_else(|| Code::InvalidParams.err("target is required"))?;
    let path = expand_path(
        ctx.env,
        text(params, "path").ok_or_else(|| Code::InvalidParams.err("path is required"))?,
    )?;
    let locator = text(params, "locator");
    let matches: Vec<Review> = drift
        .inspect(target)?
        .into_iter()
        .filter(|r| r.region.path == path)
        .filter(|r| locator.is_none_or(|l| r.region.locator.as_deref() == Some(l)))
        .collect();
    match matches.len() {
        1 => Ok(matches.into_iter().next().expect("one")),
        0 => Err(Code::NotFound.err("no managed fragment of that target at that path")),
        _ => Err(Code::InvalidParams
            .err("that file holds several managed fragments; pass locator")
            .details(
                json!({"locators": matches.iter().map(|r| &r.region.locator).collect::<Vec<_>>()}),
            )),
    }
}

/// Entries of the fragment that wait for a decision on this machine, or that it undid: their
/// native text is still the approved version, not the library's.
fn waiting(ledger: &Ledger, review: &Review) -> Vec<String> {
    let target = &review.region.target;
    ledger
        .held
        .iter()
        .map(|h| &h.key)
        .chain(ledger.pins.iter().map(|p| &p.key))
        .filter(|k| &k.target == target && review.candidates.iter().any(|c| c.id == k.id))
        .map(|k| k.to_string())
        .collect()
}

/// What a request asks for: the fragment, the action if it names one, and whether the
/// fragment is judged [as approved](Inputs::as_approved).
struct Requested {
    review: Review,
    action: Option<Action>,
    approved: bool,
}

/// Run `call` on the one review the request addresses, once this machine may act on it.
///
/// A waiting entry is decided through `sync.decide`, and that needs its hand edit gone first:
/// until then only what this machine approved can be restored.
fn requested<T>(
    ctx: &Ctx,
    params: &Value,
    call: impl FnOnce(&Drift<'_>, Requested) -> Result<T>,
) -> Result<T> {
    let mut inputs = Inputs::load(ctx)?;
    let own;
    let lock = match ctx.lock {
        Some(lock) => lock,
        None => {
            own = ctx.env.lock()?;
            &own
        }
    };
    let action = action(params)?;
    let ledger = effective_ops::ledger(ctx.env)?;
    if matches!(action, Some(Action::Reclaim)) {
        crate::v2::secrets::publish::Vault::open(ctx.env)?.require_member()?;
    }
    let mut review = inputs.with(ctx, lock, |drift| addressed(ctx, drift, params))?;
    let mut pairs = inputs.pairs.iter();
    if pairs.any(|(i, t)| t.id == review.region.target && inputs.host.silent(i)) {
        return Err(ctx.env.probes().no_answer());
    }
    let items = waiting(&ledger, &review);
    let approved = !items.is_empty() && action == Some(Action::Restore);
    if approved {
        inputs = inputs.as_approved(ctx, &ledger)?;
        review = inputs.with(ctx, lock, |drift| addressed(ctx, drift, params))?;
    } else if !items.is_empty() && action.is_some() {
        return Err(Code::Blocked
            .err("this fragment's entry waits for a decision on this machine; only its approved text can be restored before that")
            .details(json!({
                "items": items,
                "next": "undo the hand edit with action restore, then list the entry with sync.held and accept or revoke it with sync.decide",
            })));
    }
    inputs
        .with(ctx, lock, |drift| {
            call(
                drift,
                Requested {
                    review,
                    action,
                    approved,
                },
            )
        })
        .map_err(|e| ctx.env.probes().or_silent(e))
}

fn required(action: Option<Action>) -> Result<Action> {
    action.ok_or_else(|| Code::InvalidParams.err("action must be reclaim, restore or unmanage"))
}

/// `local.reclaim_preview`: what `local.reclaim` would do for the same request, with what the
/// person's edit was. Without an action it is the edit alone, and there is nothing to run.
/// Nothing is written.
pub(super) fn reclaim_preview(ctx: &Ctx, params: &Value) -> Result<Value> {
    Writer::new(ctx.env.paths()).settled()?;
    let differ = Differ::new(ctx.env.home(), native_ops::confidential(ctx)?);
    requested(ctx, params, |drift, asked| {
        let Some(action) = asked.action else {
            return Ok(json!({"edit": drift.edit(&asked.review, &differ)?}));
        };
        let shows = drift.show(&asked.review, action, &differ)?;
        Ok(json!({
            "binding": shows.preview.binding.digest()?,
            "effects": shows.preview.effects,
            "other_targets": shows.preview.review.other_targets,
            "native": shows.native,
            "source": shows.source,
            "edit": shows.edit,
        }))
    })
}

pub(super) fn reclaim_prepare(ctx: &Ctx, params: &Value) -> Result<Prepared> {
    let (preview, approved) = requested(ctx, params, |drift, asked| {
        let preview = drift.prepare(&asked.review, required(asked.action)?)?;
        Ok((preview, asked.approved))
    })?;
    let binding = preview.binding.digest()?;
    if text(params, "plan").is_some_and(|p| p != binding) {
        return Err(
            Code::PlanChanged.err("the hand edit changed since it was previewed; preview again")
        );
    }
    Ok(Prepared {
        binding: preview.binding,
        effects: preview.effects,
        summary: preview.summary,
        details: Vec::new(),
        state: Box::new(ReclaimPlan {
            review: preview.review,
            action: preview.action,
            approved,
        }),
    })
}

pub(super) fn reclaim_commit(
    ctx: &Ctx,
    tx: Tx,
    prepared: Prepared,
    confirmation: Option<Confirmation>,
) -> Result<Value> {
    let confirmation = confirmation
        .ok_or_else(|| Code::NeedsLocalConfirmation.err("a reclaim is always confirmed locally"))?;
    let plan: ReclaimPlan = downcast(prepared)?;
    let mut inputs = Inputs::load(ctx)?;
    if plan.approved {
        inputs = inputs.as_approved(ctx, &effective_ops::ledger(ctx.env)?)?;
    }
    let resolution = inputs.with(ctx, &tx.lock, |drift| {
        drift.apply(
            &plan.review,
            plan.action,
            &confirmation,
            Some(&inputs.active.state.repo),
        )
    })?;
    let mut out = json!({
        "action": plan.action,
        "target": plan.review.region.target,
        "commit": resolution.commit,
        "receipt": resolution.receipt.as_ref().map(|r| &r.id),
        "next": "the reclaimed source went through this machine's apply rules (C4); nothing was pushed until the next sync",
    });
    // Review B M2: the confirmed reclaim commit goes through C4 in the same transaction, so
    // the effective ledger, the ownership record and the active worktree move with it. The
    // reclaimed region already holds the new text and is only re-recorded; other readers of
    // the same source follow the ordinary risk tiers (auto for plain text, held otherwise).
    if let Some(commit) = &resolution.commit {
        out["apply"] = match super::effective_ops::round(ctx.env, &tx.lock, commit, None) {
            Ok(report) => report,
            Err(e) => json!({"error": e}),
        };
    }
    Ok(out)
}

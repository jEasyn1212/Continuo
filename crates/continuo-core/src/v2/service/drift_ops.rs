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
        writer::Writer,
    },
    Result,
};
use serde_json::{json, Value};

/// Everything a `Drift` borrows, owned in one place.
struct Inputs {
    active: Active,
    host: AdapterHost,
    writer: Writer,
    pairs: Vec<(Instance, ResolvedTarget)>,
    unavailable: Vec<Value>,
    /// While C4 holds the active worktree back, the entries it waits on: the fragments are
    /// judged against what this machine has live, the effective ledger's landings (review B N2).
    held_back: Option<Vec<String>>,
}

impl Inputs {
    fn load(ctx: &Ctx) -> Result<Self> {
        let host = AdapterHost::new(ctx.env.home());
        let writer = Writer::new(ctx.env.paths());
        if let Some(live) = Live::load(ctx.env)? {
            return Ok(Self {
                held_back: Some(live.back.ledger.waiting(None)),
                active: live.active,
                host,
                writer,
                pairs: live.pairs,
                unavailable: Vec::new(),
            });
        }
        let approved = Approved::load(ctx.env)?;
        let (pairs, unavailable) = {
            let view = approved.opened(ctx.env)?;
            let expansion = approved.expansion(ctx.env, &view)?;
            let (resolved, failed) = targets::resolve_all(ctx.env, &view, &expansion);
            (
                resolved
                    .into_iter()
                    .map(|r| (r.instance, r.target))
                    .collect::<Vec<_>>(),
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
            unavailable,
            held_back: None,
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
/// actions that would resolve it. Takes the transaction lock briefly to read the receipts.
pub(super) fn status(ctx: &Ctx, _: &Value) -> Result<Value> {
    let inputs = Inputs::load(ctx)?;
    let lock = ctx.env.lock()?;
    let mut rows = Vec::new();
    for (_, target) in &inputs.pairs {
        let reviews = inputs.with(ctx, &lock, |d| d.inspect(&target.id))?;
        rows.push(json!({"target": target.id, "agent": target.agent, "regions": reviews}));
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
    if let Some(report) = super::takeover_ops::status(ctx.env, &lock)? {
        out["takeover"] = report;
    }
    Ok(out)
}

struct ReclaimPlan {
    review: Review,
    action: Action,
}

fn action(params: &Value) -> Result<Action> {
    match text(params, "action") {
        Some("reclaim") => Ok(Action::Reclaim),
        Some("restore") => Ok(Action::Restore),
        Some("unmanage") => Ok(Action::Unmanage),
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

/// An entry that waits for a decision on this machine, or that it undid, is decided through
/// `sync.decide` first: its native region is still the approved version, not the library's.
fn refuse_waiting(ledger: &Ledger, review: &Review) -> Result<()> {
    let target = &review.region.target;
    let waiting: Vec<String> = ledger
        .held
        .iter()
        .map(|h| &h.key)
        .chain(ledger.pins.iter().map(|p| &p.key))
        .filter(|k| &k.target == target && review.candidates.iter().any(|c| c.id == k.id))
        .map(|k| k.to_string())
        .collect();
    if waiting.is_empty() {
        return Ok(());
    }
    Err(Code::Blocked
        .err("this fragment's entry waits for a decision on this machine; decide it before reclaiming")
        .details(json!({
            "items": waiting,
            "next": "list it with sync.held and accept or revoke it with sync.decide",
        })))
}

/// Run `call` on the one review the request addresses, once this machine may act on it.
fn requested<T>(
    ctx: &Ctx,
    params: &Value,
    call: impl FnOnce(&Drift<'_>, &Review, Action) -> Result<T>,
) -> Result<T> {
    let inputs = Inputs::load(ctx)?;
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
    if matches!(action, Action::Reclaim) {
        crate::v2::secrets::publish::Vault::open(ctx.env)?.require_member()?;
    }
    inputs.with(ctx, lock, |drift| {
        let review = addressed(ctx, drift, params)?;
        refuse_waiting(&ledger, &review)?;
        call(drift, &review, action)
    })
}

/// `local.reclaim_preview`: what `local.reclaim` would do for the same request, with what the
/// person's edit was. Nothing is written.
pub(super) fn reclaim_preview(ctx: &Ctx, params: &Value) -> Result<Value> {
    Writer::new(ctx.env.paths()).settled()?;
    let differ = Differ::new(ctx.env.home(), native_ops::confidential(ctx)?);
    let shows = requested(ctx, params, |drift, review, action| {
        drift.show(review, action, &differ)
    })?;
    Ok(json!({
        "binding": shows.preview.binding.digest()?,
        "effects": shows.preview.effects,
        "other_targets": shows.preview.review.other_targets,
        "native": shows.native,
        "source": shows.source,
        "edit": shows.edit,
    }))
}

pub(super) fn reclaim_prepare(ctx: &Ctx, params: &Value) -> Result<Prepared> {
    let preview = requested(ctx, params, |drift, review, action| {
        drift.prepare(review, action)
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
        state: Box::new(ReclaimPlan {
            review: preview.review,
            action: preview.action,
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
    let inputs = Inputs::load(ctx)?;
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

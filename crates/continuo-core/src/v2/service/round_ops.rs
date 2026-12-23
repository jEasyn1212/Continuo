//! `sync.run`: one round at a time (`RoundLock`), with the transaction lock held only while this
//! machine's own state is read or changed.
//!
//! 1. locked: recover, the checks before any sync, the recorded approval and baseline;
//! 2. network: recognize the remote, fetch its `main` to a ref of its own, and look once more
//!    whether both are still the same;
//! 3. locked, no network: judge that commit against the head, approval and baseline of now,
//!    merge, run the effective round and decide exactly which commit to publish;
//! 4. network: publish that commit;
//! 5. locked: move the baseline to it.
//!
//! Nothing decided before a network step is used after it without being read again. A crash
//! anywhere needs no record of its own: a fetched ref is only a cache, an integrated `main` is
//! published by the next round, and a push that was not recorded is found on the remote.
use super::{
    recover,
    repo_ops::{applied, settled, sync_plan, SyncPlan},
    state::{active, trusted_staging},
    Ctx,
};
use crate::{
    v2::{
        contract::{cancel, error::Code, Origin, RoundLock, TxLock},
        effective::status::{SourceStop, Status},
        git::publish::{Approval, Outgoing, RecipientReview, Sent, Staging},
        secrets::publish::Vault,
    },
    Result,
};
use serde_json::{json, Value};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

/// All network time of a round. A remote that stops answering must not keep the operations that
/// wait for the round (publishing a secret, revoking a device) for long, least of all when
/// nobody asked for the round.
const NETWORK: Duration = Duration::from_secs(90);
const NETWORK_BACKGROUND: Duration = Duration::from_secs(30);
/// On top of it, to find out what became of a push that got no answer.
const RECONCILE: Duration = Duration::from_secs(15);
/// What the remote said last is only used this long after it: a longer wait for the transaction
/// lock gives the lock back and asks again.
const FRESH: Duration = Duration::from_secs(3);
/// How long a background round looks for a free moment to record what it pushed.
const RECORD: Duration = Duration::from_secs(10);

pub(super) fn run(ctx: &Ctx, _: &Value) -> Result<Value> {
    // Before anything is created on a machine without a library.
    active(ctx.env)?;
    let round = Arc::new(ctx.env.round()?);
    let background = ctx.caller.origin() == Origin::Background;
    let mut left = ctx.env.network.unwrap_or(match background {
        true => NETWORK_BACKGROUND,
        false => NETWORK,
    });
    let (s, approval) = {
        let lock = ctx.env.lock()?.with_round(round.clone());
        recover(ctx.env, &lock)?;
        let plan = sync_plan(ctx)?;
        let s = trusted_staging(ctx.env, &plan.state);
        let Some(url) = &plan.remote else {
            s.check_sync(&plan.head, None, None)?;
            ctx.caller.cancel().check()?;
            return Ok(cancel::uncancellable(|| {
                let mut value = applied(ctx, &lock, &plan.head, None);
                value["head"] = json!(plan.head);
                value["remote"] = Value::Null;
                value["pushed"] = json!(false);
                value
            }));
        };
        // An interrupted device request is settled first, in one piece like the request itself:
        // the one time a round looks at the remote under the transaction lock.
        let mut vault = Vault::open(ctx.env)?;
        within(&mut left, || {
            cancel::uncancellable(|| vault.resume_enrollment(&lock))
        })?;
        let approval = s.approval(url)?;
        (s, approval)
    };
    let observed = within(&mut left, || s.observe(&round, &approval))?;
    let at = super::effective_ops::now();

    // A person's operation goes first: a background round that finds one gives up here (its
    // environment never waits), with nothing changed but the fetched ref.
    let lock = lock_while_fresh(ctx, &round, &s, &approval, observed.as_deref(), &mut left)?;
    cancel::uncancellable(|| {
        let (mut value, out) = received(ctx, &lock, &approval, observed.as_deref(), at)?;
        drop(lock);
        let mut recorded = true;
        let pushed = match &out {
            None => false,
            Some(out) => {
                let pushed = publish(&round, &s, out, &mut left)?;
                match lock_to_record(ctx, background) {
                    Ok(lock) => s.record_sent(&lock, out)?,
                    // It is on the remote either way; the next round finds it there.
                    Err(e) if Code::Busy.is(&e) => recorded = false,
                    Err(e) => return Err(e),
                }
                pushed
            }
        };
        // Commits made meanwhile are not published yet, and are counted as such.
        let head = s
            .head()?
            .ok_or_else(|| Code::NotFound.err("no staging history"))?;
        let remote = match &out {
            Some(out) => Some(out.head().to_owned()),
            None => s.anchor()?,
        };
        value["unpushed"] = match &remote {
            Some(remote) => json!(s.ahead(remote, &head)?),
            None => json!(null),
        };
        value["head"] = json!(head);
        value["remote"] = json!(remote);
        value["pushed"] = json!(pushed);
        value["recorded"] = json!(recorded);
        Ok(value)
    })
}

/// Run a network step within what is left of the round's network time.
fn within<T>(left: &mut Duration, step: impl FnOnce() -> T) -> T {
    let start = Instant::now();
    let result = cancel::with_deadline(start + *left, step);
    *left = left.saturating_sub(start.elapsed());
    result
}

/// The transaction lock for step 3, with the remote verified at most `FRESH` before it. Others
/// may keep this machine busy; then the round gives up like any operation that waits too long.
fn lock_while_fresh(
    ctx: &Ctx,
    round: &RoundLock,
    s: &Staging,
    approval: &Approval,
    observed: Option<&str>,
    left: &mut Duration,
) -> Result<TxLock> {
    for _ in 0..3 {
        let start = Instant::now();
        let lock = ctx.env.lock()?;
        recover(ctx.env, &lock)?;
        ctx.caller.cancel().check()?;
        let Some(tip) = observed.filter(|tip| approval.is_news(tip)) else {
            return Ok(lock);
        };
        if start.elapsed() <= FRESH {
            return Ok(lock);
        }
        drop(lock);
        within(left, || s.confirm(round, approval, tip))?;
    }
    Err(Code::Busy.err("other operations of this machine kept the round waiting"))
}

/// Step 3: everything that is decided and written here, without the network.
fn received(
    ctx: &Ctx,
    lock: &TxLock,
    approval: &Approval,
    observed: Option<&str>,
    at: u64,
) -> Result<(Value, Option<Outgoing>)> {
    let SyncPlan {
        mut head,
        remote,
        state,
    } = sync_plan(ctx)?;
    let url = remote.ok_or_else(|| Code::PlanChanged.err("the remote was removed"))?;
    let s = trusted_staging(ctx.env, &state);
    let drafts = s.source_drafts(&state.repo)?;
    let vault = Vault::open(ctx.env)?;
    let check = |r: &RecipientReview<'_>| vault.check(lock, r);
    if let Some(i) = s.receive(lock, approval, observed, &head, &drafts, &check)? {
        if i.local() != i.base() {
            vault.require_member()?;
        }
        if !i.conflicts().is_empty() || !i.overlapping_drafts().is_empty() {
            let stop = SourceStop {
                local: head,
                remote: i.remote().into(),
                stamp: i.stamp()?,
                conflicts: i.conflicts().clone(),
                drafts: i.overlapping_drafts().clone(),
            };
            let mut status = Status::load(ctx.env.paths())?;
            status.fetched_at = Some(at);
            status.source = Some(stop);
            status.save(lock)?;
            return Err(Code::Blocked.err("review source conflicts before applying or publishing")
                .details(json!({"source":status.source,"conflicts":i.conflicts(),"drafts":i.overlapping_drafts(),
                    "next":if i.overlapping_drafts().is_empty() {"sync.resolve"} else {"review local drafts and run sync again"}})));
        }
        head = s.integrate_fetched(lock, &i, &drafts, &check)?;
    }
    settled(ctx, lock, at)?;
    let value = applied(ctx, lock, &head, Some(at));
    let vault = Vault::open(ctx.env)?;
    let out = s.outgoing(lock, &url, &head, &|r| vault.check(lock, r))?;
    Ok((value, out))
}

/// Step 4. A lost answer is not proof that nothing arrived; the same remote is asked, and the
/// push is never repeated to find out.
fn publish(round: &RoundLock, s: &Staging, out: &Outgoing, left: &mut Duration) -> Result<bool> {
    let e = match within(left, || s.send(round, out))? {
        Sent::Done { updated } => return Ok(updated),
        Sent::Unclear(e) => e,
    };
    let (state, next) = match within(&mut { RECONCILE }, || s.arrived(round, out)) {
        Some(true) => return Ok(true),
        Some(false) => (
            "not_published",
            "nothing reached the remote; run sync again to plan anew",
        ),
        None => (
            "unknown",
            "the push may have arrived; nothing is retried until the remote is checked again",
        ),
    };
    let mut details = e.details.clone().unwrap_or_else(|| json!({}));
    details["publication"] = json!(state);
    details["next"] = json!(next);
    Err(e.details(details))
}

/// A background round never stands in line in front of a person: it only looks, now and then,
/// whether the lock is free.
fn lock_to_record(ctx: &Ctx, background: bool) -> Result<TxLock> {
    let until = Instant::now() + RECORD;
    loop {
        match ctx.env.lock() {
            Err(e) if background && Code::Busy.is(&e) && Instant::now() < until => {
                std::thread::sleep(Duration::from_millis(100));
            }
            other => return other,
        }
    }
}

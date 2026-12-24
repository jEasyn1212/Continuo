//! `sync.run`: one round at a time (`RoundLock`), with the transaction lock held only while this
//! machine's own state is read or changed.
//!
//! 1. locked: recover, the checks before any sync, the recorded approval and baseline;
//! 2. network: recognize the remote, fetch its `main` to a ref of its own, and look once more
//!    whether both are still the same. Then the agents are asked for their versions, all at the
//!    same time and without the transaction lock;
//! 3. locked, no network: judge that commit against the head, approval and baseline of now,
//!    merge, run the effective round and decide exactly which commit to publish;
//! 4. network: publish that commit;
//! 5. locked: move the baseline to it.
//!
//! Nothing decided before a network step is used after it without being read again. A crash
//! anywhere needs no record of its own: a fetched ref is only a cache, an integrated `main` is
//! published by the next round, and a push that was not recorded is found on the remote.
use super::{
    asked_first, effective_ops, recover,
    repo_ops::{applied, settle_publication, settled, sync_plan, SyncPlan},
    state::{active, trusted_staging},
    unchanged::Unchanged,
    Ctx,
};
use crate::{
    v2::{
        contract::{cancel, error::Code, Origin, RoundLock, TxLock},
        effective::status::{SourceStop, Status},
        git::publish::{unanswered, Approval, Outgoing, RecipientReview, Staging},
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
pub(super) const UNANSWERED: &str =
    "the push may have arrived; nothing is retried until the remote is checked again";
/// What the remote said last is only used this long after it: a longer wait for the transaction
/// lock gives the lock back and asks again.
const FRESH: Duration = Duration::from_secs(3);
/// How long a round looks for a free moment to record what it pushed. Until that is on record no
/// secret can be released here, so it waits longer than anything else does for the lock. Whoever
/// has it meanwhile does not wait for this round: what needs both locks takes this one's first.
pub(super) const RECORD: Duration = Duration::from_secs(60);

pub(super) fn run(ctx: &Ctx, _: &Value) -> Result<Value> {
    // What became of an interrupted publication is told whatever else the round comes to.
    let mut publication = Value::Null;
    let mut result = round(ctx, &mut publication);
    if !publication.is_null() {
        match &mut result {
            Ok(value) => value["settled"] = publication,
            Err(e) => return Err(with(e.clone(), &json!({"settled": publication}))),
        }
    }
    result
}

fn round(ctx: &Ctx, publication: &mut Value) -> Result<Value> {
    // Before anything is created on a machine without a library.
    active(ctx.env)?;
    let round = Arc::new(ctx.env.round()?);
    let background = ctx.caller.origin() == Origin::Background;
    let mut left = ctx.env.network.unwrap_or(match background {
        true => NETWORK_BACKGROUND,
        false => NETWORK,
    });
    let (s, approval) = {
        let lock = asked_first(ctx.env, || {
            let lock = ctx.env.lock()?.with_round(round.clone());
            recover(ctx.env, &lock)?;
            Ok(lock)
        })?;
        // An interrupted publication is settled first, in one piece like the publication itself:
        // the one time a round uses the remote under the transaction lock.
        let settled = within(&mut left, || {
            cancel::uncancellable(|| settle_publication(ctx, &lock))
        })?;
        *publication = settled.unwrap_or_default();
        let plan = sync_plan(ctx)?;
        let s = trusted_staging(ctx.env, &plan.state);
        let Some(url) = &plan.remote else {
            s.check_sync(&plan.head, None, None)?;
            drop(lock);
            return alone(ctx, &round);
        };
        let approval = s.approval(url)?;
        (s, approval)
    };
    let observed = within(&mut left, || s.observe(&round, &approval))?;
    let at = super::effective_ops::now();

    // A person's operation goes first: a background round that finds one gives up here (its
    // environment never waits), with nothing changed but the fetched ref.
    let news = observed.as_deref().filter(|tip| approval.is_news(tip));
    let confirm = news.map(|tip| || s.confirm(&round, &approval, tip).map(drop));
    let lock = lock_while_fresh(ctx, confirm, &mut left)?;
    // Written in one piece. A cancellation counts again after it: what was not sent stays here.
    let Received {
        mut value,
        out,
        merged,
    } = cancel::uncancellable(|| received(ctx, &lock, &approval, observed.as_deref(), at))?;
    drop(lock);
    // From here on a failure has to say what did happen.
    let received = json!({
        "received": merged,
        "applied": value["apply"]["applied"].as_array().map_or(0, Vec::len),
    });
    let mut pushed = false;
    if let Some(out) = &out {
        pushed = publish(ctx, &round, &s, out, &mut left).map_err(|e| with(e, &received))?;
    }
    cancel::uncancellable(|| {
        let mut recorded = true;
        let published = |recorded: bool| {
            let mut facts = received.clone();
            if let Some(out) = &out {
                facts["publication"] = json!("published");
                facts["remote"] = json!(out.head());
                facts["sent"] = json!(if pushed { out.count() } else { 0 });
                facts["recorded"] = json!(recorded);
            }
            facts
        };
        if let Some(out) = &out {
            let record = lock_to_record(ctx).and_then(|lock| s.record_sent(&lock, out));
            match record {
                Ok(()) => {}
                // It is on the remote either way; the next round finds it there.
                Err(e) if Code::Busy.is(&e) => recorded = false,
                Err(e) => return Err(with(e, &published(false))),
            }
        }
        // Commits made meanwhile are not published yet, and are counted as such.
        let rest = || -> Result<(String, Option<String>, Option<usize>)> {
            let head = s
                .head()?
                .ok_or_else(|| Code::NotFound.err("no staging history"))?;
            let remote = match &out {
                Some(out) => Some(out.head().to_owned()),
                None => s.anchor()?,
            };
            let unpushed = match &remote {
                Some(remote) => Some(s.ahead(remote, &head)?),
                None => None,
            };
            Ok((head, remote, unpushed))
        };
        let (head, remote, unpushed) = rest().map_err(|e| with(e, &published(recorded)))?;
        value["head"] = json!(head);
        value["remote"] = json!(remote);
        value["unpushed"] = json!(unpushed);
        value["pushed"] = json!(pushed);
        value["sent"] = json!(out.as_ref().filter(|_| pushed).map_or(0, Outgoing::count));
        value["recorded"] = json!(recorded);
        Ok(value)
    })
}

/// A round of a library that has no remote. The round lock is held, so it cannot get one
/// meanwhile.
fn alone(ctx: &Ctx, round: &Arc<RoundLock>) -> Result<Value> {
    let confirm = None::<fn() -> Result<()>>;
    let lock = lock_while_fresh(ctx, confirm, &mut { Duration::ZERO })?.with_round(round.clone());
    let plan = sync_plan(ctx)?;
    trusted_staging(ctx.env, &plan.state).check_sync(&plan.head, None, None)?;
    cancel::uncancellable(|| {
        let mut value = applied(ctx, &lock, &plan.head, None, ctx.caller.can_confirm())?;
        value["head"] = json!(plan.head);
        value["remote"] = Value::Null;
        value["pushed"] = json!(false);
        Ok(value)
    })
}

/// `e`, and what is known besides.
pub(super) fn with(e: crate::Error, facts: &Value) -> crate::Error {
    let mut details = e.details.clone().unwrap_or_else(|| json!({}));
    for (key, value) in facts.as_object().into_iter().flatten() {
        details[key] = value.clone();
    }
    e.details(details)
}

/// Run a network step within what is left of the round's network time.
fn within<T>(left: &mut Duration, step: impl FnOnce() -> T) -> T {
    let start = Instant::now();
    let result = cancel::with_deadline(start + *left, step);
    *left = left.saturating_sub(start.elapsed());
    result
}

/// The transaction lock for step 3, with the remote verified at most `FRESH` before it
/// (`confirm`, when it has something new) and every agent asked for its version before it. Under
/// the lock only the programs that answered are looked at: one that was replaced meanwhile, or
/// that only the recovery of an interrupted revert needs, is asked once more without the lock,
/// and when that happens again its targets wait. Others may keep this machine busy; then the
/// round gives up like any operation that waits too long.
fn lock_while_fresh(
    ctx: &Ctx,
    confirm: Option<impl Fn() -> Result<()>>,
    left: &mut Duration,
) -> Result<TxLock> {
    let (env, probes) = (ctx.env, ctx.env.probes());
    let mut seen = Instant::now();
    let mut look_again = |seen: &mut Instant| {
        if let Some(confirm) = confirm.as_ref().filter(|_| seen.elapsed() > FRESH) {
            within(left, confirm)?;
            *seen = Instant::now();
        }
        Ok::<_, crate::Error>(())
    };
    let mut asked_again = false;
    probes.ask_anew(&effective_ops::agents(env), env.guard())?;
    look_again(&mut seen)?;
    for _ in 0..3 {
        let lock = env.lock()?;
        recover(env, &lock)?;
        ctx.caller.cancel().check()?;
        let replaced = probes.replaced(env.guard());
        let mut again = probes.needed();
        again.extend(replaced.iter().cloned());
        let settled = again.is_empty() || asked_again;
        if settled && (confirm.is_none() || seen.elapsed() <= FRESH) {
            probes.give_up(replaced);
            return Ok(lock);
        }
        drop(lock);
        if !settled {
            asked_again = true;
            probes.ask_anew(&again, env.guard())?;
        }
        look_again(&mut seen)?;
    }
    Err(Code::Busy.err("other operations of this machine kept the round waiting"))
}

struct Received {
    value: Value,
    out: Option<Outgoing>,
    /// The remote's commits became part of this library.
    merged: bool,
}

/// Step 3: everything that is decided and written here, without the network.
fn received(
    ctx: &Ctx,
    lock: &TxLock,
    approval: &Approval,
    observed: Option<&str>,
    at: u64,
) -> Result<Received> {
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
    let before = head.clone();
    let quiet = observed == Some(head.as_str()) && !approval.is_news(&head);
    let unchanged = quiet && Unchanged::now(ctx, &head)?.is_some_and(|now| now.recorded(ctx));
    if let Some(i) = s.receive(lock, approval, observed, &head, &drafts, &check, unchanged)? {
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
    // Only the App and a terminal have a person who asked for it.
    let asked = ctx.caller.can_confirm();
    let value = applied(ctx, lock, &head, Some(at), asked)
        .map_err(|e| with(e, &json!({"received": head != before})))?;
    let vault = Vault::open(ctx.env)?;
    let out = s.outgoing(lock, &url, &head, &|r| vault.check(lock, r))?;
    let failed = [&value["apply"], &value["takeover"]]
        .iter()
        .any(|part| part.get("error").is_some());
    if quiet && !unchanged && out.is_none() && !failed {
        if let Some(now) = Unchanged::now(ctx, &head)? {
            now.record(ctx, lock);
        }
    }
    Ok(Received {
        value,
        out,
        merged: head != before,
    })
}

/// Step 4. A lost answer is not proof that nothing arrived; the same remote is asked, and the
/// push is never repeated to find out. Nor is it proof that the commit is not there yet: the
/// remote may still be working on it. Only a push that did not start or was refused did not
/// arrive; anything else is left to the next round. Cancelling prevents a push that did not
/// start yet, and ends one that did.
fn publish(
    ctx: &Ctx,
    round: &RoundLock,
    s: &Staging,
    out: &Outgoing,
    left: &mut Duration,
) -> Result<bool> {
    let sent = match ctx.caller.cancel().check() {
        Ok(()) => within(left, || s.send(round, out)),
        Err(e) => Err(e),
    };
    let e = match sent {
        Err(e) if unanswered(&e) => e,
        Err(e) => {
            let e = match Code::Cancelled.is(&e) {
                true => Code::Cancelled.err("已取消，没有推送"),
                false => e,
            };
            return Err(with(
                e,
                &json!({
                    "publication": "not_published",
                    "next": "nothing reached the remote; run sync again to plan anew",
                }),
            ));
        }
        sent => return sent,
    };
    let arrived = cancel::uncancellable(|| within(&mut { RECONCILE }, || s.arrived(round, out)));
    match arrived {
        true => Ok(true),
        false => Err(with(e, &json!({"next": UNANSWERED}))),
    }
}

/// The lock to record a push under. A round somebody asked for waits in line each time; a
/// background one never stands there in front of a person, it only looks now and then whether the
/// lock is free.
fn lock_to_record(ctx: &Ctx) -> Result<TxLock> {
    let until = Instant::now() + ctx.env.record_wait;
    loop {
        match ctx.env.lock() {
            Err(e) if Code::Busy.is(&e) && Instant::now() < until => {
                std::thread::sleep(Duration::from_millis(100));
            }
            other => return other,
        }
    }
}

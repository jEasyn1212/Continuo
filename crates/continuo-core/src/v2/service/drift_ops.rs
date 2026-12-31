//! `local.status`, `local.reclaim_preview` and `local.reclaim` (B8 drift, wired by D1).
//!
//! Drift compares, per managed fragment, the receipt's base, the current native bytes and
//! what the approved library renders now. Only digests and provenance leave the service.
//! `local.reclaim` is `Confirm::Always`: the request's action chooses a preview and never
//! authorizes it; the person confirms the exact binding on this machine, and `commit` rebuilds
//! the operation under the lock and refuses when it changed.
//!
//! What a landing left behind is judged as that landing without entries, at the place it left;
//! one that is still approved although the layout dropped it, at its approved entries.
use super::{
    effective_ops,
    leaving::{self, Release},
    native_ops, own_places,
    releases::Releases,
    repo_ops::{downcast, text},
    state::{active, expand_path, trusted_staging, Active},
    targets::{self, Approved, Live},
    Ctx, Prepared, Tx,
};
use crate::{
    v2::{
        adapter::host::AdapterHost,
        contract::{
            error::Code, Changeset, Confirmation, EffectKind, Instance, Ownership, ResolvedTarget,
            TxLock,
        },
        diff::{Differ, Shown},
        drift::{
            left::{self, Left},
            Action, Drift, Records, Review, Status,
        },
        effective::{standing::Standing, Landing, Ledger},
        effects::EntryKey,
        secrets::sealed::Confidential,
        takeover::store::load_state,
        writer::Writer,
    },
    Error, Result,
};
use serde_json::{json, Value};
use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
};

type Pairs = Vec<(Instance, ResolvedTarget)>;

/// Everything a `Drift` borrows, owned in one place.
struct Inputs {
    active: Active,
    host: AdapterHost,
    writer: Writer,
    pairs: Pairs,
    /// Landings of the layout that cannot be judged now, with why.
    unavailable: Vec<(String, Error)>,
    /// By landing, the entries left out because the library's version cannot be read.
    unreadable: BTreeMap<String, Vec<Value>>,
    /// While C4 holds the active worktree back, what it waits on: the fragments are judged
    /// against what this machine has live, the effective ledger's landings (review B N2).
    held_back: Option<Value>,
    /// Only `status`, which writes nothing, reads the receipts once for all landings.
    records: Option<Records>,
}

/// The entries whose version of the library cannot be read, as the last round left them waiting:
/// by landing, like [`Inputs::unreadable`].
fn waiting_unread(ctx: &Ctx, ledger: &Ledger) -> Result<BTreeMap<String, Vec<Value>>> {
    let mut out: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for h in ledger.held.iter().filter(|h| h.unreadable()) {
        let why = h.effects.0.iter().find(|e| e.kind == EffectKind::Unknown);
        let row = unread(ctx, ledger, &h.key, why.map(|e| e.detail.as_str()))?;
        out.entry(h.key.target.clone()).or_default().push(row);
    }
    Ok(out)
}

/// An entry that waits because it cannot be read: why, when the library got that version, and
/// the version this machine goes on with.
fn unread(ctx: &Ctx, ledger: &Ledger, key: &EntryKey, why: Option<&str>) -> Result<Value> {
    let state = active(ctx.env)?.state;
    let versions = effective_ops::versions(&trusted_staging(ctx.env, &state), ledger, key)?;
    let mut row = json!({"kind": key.slot.kind(), "id": key.id, "why": why});
    effective_ops::merge(&mut row, versions);
    Ok(row)
}

impl Inputs {
    fn load(ctx: &Ctx) -> Result<Self> {
        Self::load_among(ctx, None)
    }

    fn load_among(ctx: &Ctx, read: Option<(&Records, &Ledger)>) -> Result<Self> {
        let host = ctx.env.adapters();
        let writer = Writer::new(ctx.env.paths());
        if let Some(live) = Live::load(ctx.env)? {
            let (mut pairs, mut unavailable) = (Vec::new(), Vec::new());
            for (instance, target) in live.pairs {
                match targets::still_there(ctx.env, &target.id, &instance) {
                    Ok(()) => pairs.push((instance, target)),
                    Err(e) => unavailable.push((target.id, e)),
                }
            }
            let links = leaving::holding(ctx.env, &live.back)?;
            let meanwhile = "在那以前，知识库停在这台电脑确认过的版本，别的内容按现在生效的显示";
            return Ok(Self {
                held_back: Some(live.back.told(ctx.env, &links, meanwhile)),
                unreadable: waiting_unread(ctx, &live.back.ledger)?,
                active: live.active,
                host,
                writer,
                pairs,
                unavailable,
                records: None,
            });
        }
        let approved = Approved::load(ctx.env)?;
        let (pairs, unreadable, unavailable) = {
            let view = approved.opened(ctx.env)?;
            let expansion = approved.expansion(ctx.env, &view)?;
            let (mut resolved, failed) = match read {
                Some((records, ledger)) => targets::resolve_recorded(
                    ctx.env,
                    &view,
                    &expansion,
                    Ok(&records.owned),
                    Some(ledger),
                ),
                None => targets::resolve_all(ctx.env, &view, &expansion),
            };
            let own;
            let ledger = match read {
                Some((_, ledger)) => ledger,
                None => {
                    own = effective_ops::ledger(ctx.env)?;
                    &own
                }
            };
            let taken = load_state(ctx.env.paths())?;
            for r in &mut resolved {
                let standing = Standing::of(&ledger, &taken, &r.target.id, &r.instance);
                r.keep(&ledger, standing == Standing::GivenBack);
            }
            let mut unreadable = BTreeMap::new();
            for r in resolved.iter().filter(|r| !r.unreadable.is_empty()) {
                let rows = r.unreadable.iter().map(|((slot, id), one)| {
                    let key = EntryKey::new(&r.target.id, *slot, id);
                    unread(ctx, &ledger, &key, Some(&one.words(id)))
                });
                unreadable.insert(r.target.id.clone(), rows.collect::<Result<Vec<_>>>()?);
            }
            (
                resolved
                    .into_iter()
                    .map(|r| (r.instance, r.target))
                    .collect::<Vec<_>>(),
                unreadable,
                failed,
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
            records: None,
        })
    }

    fn ownership(&self) -> Result<Cow<'_, Ownership>> {
        Ok(match &self.records {
            Some(read) => Cow::Borrowed(&read.owned),
            None => Cow::Owned(self.writer.ownership()?),
        })
    }

    /// `place` as a landing without entries, among the others: those of the layout, and the
    /// ones that left too.
    fn around(&self, place: &Landing, behind: &[Left]) -> Pairs {
        let others = self.pairs.iter().filter(|(_, t)| t.id != place.target.id);
        let mut pairs: Pairs = others.cloned().collect();
        for l in [place].into_iter().chain(behind.iter().map(|l| &l.place)) {
            if pairs.iter().all(|(_, t)| t.id != l.target.id) {
                pairs.push((l.instance.clone(), l.target.clone()));
            }
        }
        pairs
    }

    /// Whether the layout dropped `target` and this machine still has it approved.
    fn leaving(&self, ledger: &Ledger, target: &str) -> bool {
        self.held_back.is_none()
            && ledger.landings.contains_key(target)
            && self.pairs.iter().all(|(_, t)| t.id != target)
            && self.unavailable.iter().all(|(id, _)| id != target)
    }

    fn with<T>(
        &self,
        ctx: &Ctx,
        lock: &TxLock,
        call: impl FnOnce(&Drift<'_>) -> Result<T>,
    ) -> Result<T> {
        self.among(ctx, lock, &self.pairs, call)
    }

    fn among<T>(
        &self,
        ctx: &Ctx,
        lock: &TxLock,
        targets: &[(Instance, ResolvedTarget)],
        call: impl FnOnce(&Drift<'_>) -> Result<T>,
    ) -> Result<T> {
        let staging = trusted_staging(ctx.env, &self.active.state);
        let drift = Drift {
            host: &self.host,
            writer: &self.writer,
            staging: &staging,
            targets,
            lock,
            records: self.records.as_ref(),
        };
        call(&drift)
    }
}

/// Per-target state of the selected layout: each managed fragment's status, candidates and the
/// actions that would resolve it. Reads the receipts under the service's lock.
pub(super) fn status(ctx: &Ctx, _: &Value) -> Result<Value> {
    // Read without the lock only where there is no library to lock.
    let Some(lock) = ctx.lock else {
        return Err(Code::NotFound.err("initialize the library first"));
    };
    // A takeover that is not taken back completely is in the answer itself.
    if super::takeover_ops::unsettled(ctx.env, lock)?.is_none() {
        super::settled(ctx.env).map_err(|mut e| {
            let write = super::interrupted::status(ctx.env, lock);
            if let (Some(details), Ok(Some(write))) = (&mut e.details, write) {
                details["interrupted"] = write;
            }
            e
        })?;
    }
    let writer = Writer::new(ctx.env.paths());
    let records = Records::read(&writer, lock)?;
    let ledger = Ledger::load_among(ctx.env.paths(), &writer, &records.receipts)?.ledger;
    let mut inputs = Inputs::load_among(ctx, Some((&records, &ledger)))?;
    let damaged = writer.damaged_baselines(&records.receipts, lock.guard(), None);
    let selected = ledger
        .unavailable()
        .next()
        .and_then(|_| targets::selected_ids(ctx.env, lock).ok());
    inputs.records = Some(records);
    for (id, reason) in ledger
        .unavailable()
        .filter(|(id, _)| !damaged.contains_key(*id))
        .chain(&damaged)
    {
        inputs.pairs.retain(|(_, t)| &t.id != id);
        inputs.unavailable.retain(|(target, _)| target != id);
        let outside = ledger.available(id).is_err()
            && selected.as_ref().is_some_and(|(_, ids)| !ids.contains(id));
        let (why, action) = if outside {
            (format!("{reason}。配置已从这套配置中移除，请在本机确认放弃损坏记录（local.apply，action 填 abandon），不会改动文件。"), json!({"abandon": true}))
        } else {
            (format!("{reason}。请在这台电脑上重新写入。如果 agent 目录已移除，请先从这套配置中移除它并同步，再放弃损坏记录。"), json!({"reapply":true}))
        };
        inputs
            .unavailable
            .push((id.clone(), Code::Blocked.err(why).details(action)));
    }
    let behind = left::left(&ledger, &*inputs.ownership()?, &inputs.host);
    let takeover = load_state(ctx.env.paths())?;
    let releases = match ledger.nothing_released() {
        true => None,
        false => Some(Releases::load(ctx.env, &ledger)?),
    };
    // A write that was cut off: what is there may be its own doing, and not a hand edit.
    let unfinished = releases.as_ref().and_then(Releases::unfinished);
    // What a person has to do about the secrets in the files of a landing, and in those it had
    // before.
    let secrets = |target: &str| -> Vec<String> {
        let steps = releases.iter().flat_map(|r| r.steps(&ledger, target));
        steps.map(|(_, words)| words.to_owned()).collect()
    };
    let secrets_behind = |target: &str| -> Vec<String> {
        let steps = releases.iter().flat_map(|r| r.behind(target));
        steps.map(|(_, words)| words.to_owned()).collect()
    };
    let mut rows = Vec::new();
    for (instance, target) in &inputs.pairs {
        let mut reviews = inputs.with(ctx, lock, |d| d.inspect(&target.id))?;
        // What it left where it was before is listed there.
        reviews.retain(|r| behind.iter().all(|l| !has(l, r)));
        // The library's version of a waiting entry is decided elsewhere; `requested` only
        // restores the approved one.
        for review in &mut reviews {
            if !review.actions.is_empty() && !waiting(&ledger, review).is_empty() {
                review.actions = vec![Action::Restore];
            }
        }
        let kept = inputs.with(ctx, lock, |d| d.kept_packages(&target.id, &mut reviews))?;
        let mut steps = BTreeSet::new();
        for review in &reviews {
            let obstacle = inputs.with(ctx, lock, |d| d.obstacle(review))?;
            steps.extend(obstacle.map(|e| e.message));
        }
        for words in secrets(&target.id) {
            // What keeps the file from being read is in there too.
            steps.retain(|said| !words.contains(said.as_str()));
            steps.insert(words);
        }
        if behind.iter().all(|l| l.place.target.id != target.id) {
            steps.extend(secrets_behind(&target.id));
        }
        let mut row = json!({
            "target": target.id,
            "agent": target.agent,
            "regions": reviews,
            "kept_packages": kept,
            "manual_steps": steps,
        });
        let standing = Standing::of(&ledger, &takeover, &target.id, instance);
        match standing {
            // The whole takeover says so (`takeover.lost`, `takeover.alerts`).
            Standing::Open | Standing::Lost | Standing::WrittenBack => {}
            Standing::GivenBack => {
                let g = takeover.given_back(&target.id, instance);
                row["given_back"] = json!(g.map(|g| json!({"batch_id": g.batch_id, "at": g.at})));
            }
            Standing::Abandoned => row["abandoned"] = json!(Standing::ABANDONED),
            Standing::NotStarted => row["not_started"] = json!(true),
        }
        if let Some(stopped) = targets::stopped(ctx.env, instance) {
            row["stopped"] = json!(stopped);
        }
        if standing == Standing::Open {
            if let Some(newer) = targets::newer(ctx.env, instance) {
                row["newer"] = json!(newer);
            }
            let look = |d: &Drift<'_>| Ok(own_places::rows(d, &ledger, (instance, target)));
            let own = inputs.with(ctx, lock, look)?;
            if !own.is_empty() {
                row["own"] = json!(own);
            }
        }
        if let Some(entries) = inputs.unreadable.get(&target.id) {
            row["unreadable"] = json!(entries);
        }
        rows.push(row);
    }
    let unavailable: Vec<Value> = (inputs.unavailable.iter())
        .map(|(id, e)| json!({"target": id, "error": {"code": e.code, "message": e.message, "details": e.details}}))
        .collect();
    let mut left = left_rows(ctx, &inputs, lock, &ledger, &behind)?;
    let mut told = BTreeSet::new();
    for row in &mut left {
        let target = row["target"].as_str().unwrap_or_default().to_owned();
        let steps = row["manual_steps"].as_array_mut();
        // One landing may have left several places.
        if let Some(steps) = steps.filter(|_| told.insert(target.clone())) {
            let here = inputs.pairs.iter().any(|(_, t)| t.id == target);
            let mut words = secrets_behind(&target);
            words.extend((!here).then(|| secrets(&target)).into_iter().flatten());
            steps.extend(words.into_iter().map(Value::from));
        }
        if let (Some(words), Some(steps)) = (unfinished, row["manual_steps"].as_array_mut()) {
            if !steps.is_empty() {
                *steps = vec![json!(words)];
            }
        }
    }
    let mut out = json!({"targets": rows, "unavailable": unavailable, "left": left});
    // Files that hold encrypted content and that another program opened to other users again.
    // This is not a hand edit: the next write makes them private.
    let staging = trusted_staging(ctx.env, &inputs.active.state);
    let exposed = Confidential::load(&staging).exposed(&*inputs.ownership()?);
    if !exposed.is_empty() {
        out["readable_by_others"] = json!({
            "paths": exposed,
            "next": "这些文件里有加密内容，现在别的账户也能读；下一次写入（local.apply）会改回只有自己能读",
        });
    }
    if let Some(back) = &inputs.held_back {
        out["held_back"] = back.clone();
    }
    // C5: the live takeover batch, an unfinished revert and legacy write-back. A sync records
    // write-back; this only looks.
    if let Some(report) = super::takeover_ops::status(ctx.env, lock)? {
        out["takeover"] = report;
    }
    if let Some(write) = super::interrupted::status(ctx.env, lock)? {
        out["interrupted"] = write;
    }
    Ok(out)
}

/// Whether `review` is about something `left` has.
fn has(left: &Left, review: &Review) -> bool {
    let region = &review.region;
    left.place.target.id == region.target
        && (left.regions).contains(&(region.path.clone(), region.locator.clone()))
}

/// Landings the layout no longer has while something of them is still here: `waiting` when the
/// removal waits for a decision, `left` when only what could not go along is there.
fn left_rows(
    ctx: &Ctx,
    inputs: &Inputs,
    lock: &TxLock,
    ledger: &Ledger,
    behind: &[Left],
) -> Result<Vec<Value>> {
    let mut rows = Vec::new();
    let leaving: Vec<_> = (ledger.landings.iter())
        .filter(|(id, _)| inputs.leaving(ledger, id))
        .collect();
    if !leaving.is_empty() {
        let approved = ledger.rendered(ctx.env.paths())?;
        for (id, landing) in leaving {
            let mut reviews = inputs.among(ctx, lock, &approved, |d| d.inspect(id))?;
            let mut steps = Vec::new();
            for r in &mut reviews {
                // What is gone already does not keep the rest here.
                let edited = !r.actions.is_empty() && r.status != Status::Deleted;
                r.actions.retain(|a| *a == Action::Restore);
                if waiting(ledger, r).is_empty() {
                    r.actions.clear();
                }
                if edited {
                    steps.push(format!(
                        "{} 被手改过，要先恢复成批准过的样子，才能接受这份配置的移除（命令行是 local.reclaim 的 restore，再 sync.decide）",
                        r.region.path.display()
                    ));
                }
            }
            let mut row = json!({
                "target": id,
                "agent": landing.instance.agent,
                "home": landing.instance.home,
                "state": "waiting",
                "waiting": ledger.waiting(Some(id)),
                "removable": false,
                "regions": reviews,
                "kept_packages": [],
                "manual_steps": steps,
            });
            if let Some(stopped) = targets::stopped(ctx.env, &landing.instance) {
                row["stopped"] = json!(stopped);
            }
            rows.push(row);
        }
    }
    for place in leaving::places(ctx.env, ledger)? {
        let at = &place.left.place;
        let here = inputs.around(at, behind);
        let look = |d: &Drift<'_>| d.inspect(&at.target.id);
        let mut reviews = inputs.among(ctx, lock, &here, look)?;
        reviews.retain(|r| has(&place.left, r));
        for r in &mut reviews {
            let region = (r.region.path.clone(), r.region.locator.clone());
            let unseen = place.unseen.get(&region);
            if place.waits.is_some() || unseen.is_some() || place.retired.hides(&region) {
                r.status = Status::Blocked;
                r.actions.clear();
                if unseen.is_some_and(|why| why.final_if_asked()) {
                    r.actions.push(Action::Unmanage);
                }
            } else if r.status == Status::Remove && place.retired.keeps(&r.region.path) {
                r.status = Status::Kept;
            }
        }
        let mut row = json!({
            "target": at.target.id,
            "agent": at.instance.agent,
            "home": at.instance.home,
            "state": "left",
            "waiting": [],
            "removable": place.removable(),
            "regions": reviews,
            "kept_packages": place.retired.kept,
            "manual_steps": place.steps(),
        });
        if let (Some(why), Some(message)) = (&place.waits, place.waiting()) {
            row["error"] = json!({
                "code": why.code,
                "message": message,
                "details": {"target": at.target.id, "home": at.instance.home},
            });
        }
        rows.push(row);
    }
    Ok(rows)
}

/// The landings a fragment is judged among.
enum Basis {
    /// The approved library.
    Library,
    /// Every landing at the versions this machine approved, whatever the library has by now.
    Approved,
    /// See [`Inputs::around`].
    Left(Box<Landing>),
}

impl Basis {
    fn choose(&self, ctx: &Ctx, inputs: &mut Inputs, ledger: &Ledger) -> Result<()> {
        match self {
            Self::Library => {}
            Self::Approved => inputs.pairs = ledger.rendered(ctx.env.paths())?,
            Self::Left(place) => {
                let owned = inputs.writer.ownership()?;
                let behind = left::left(ledger, &owned, &inputs.host);
                inputs.pairs = inputs.around(place, &behind);
            }
        }
        Ok(())
    }
}

struct ReclaimPlan {
    review: Review,
    action: Action,
    basis: Basis,
}

/// See [`leaving::release`].
struct LettingGo {
    target: String,
    changes: Changeset,
    released: BTreeSet<String>,
}

impl LettingGo {
    /// What a person does who wants it back. A place with a released secret is not taken back
    /// as it was: the release has to go first. A takeover is not named: it would put
    /// the library's text there instead.
    fn next(&self) -> String {
        let gone = "记录去掉了，文件没有动；这份配置回来以后也不会写那里";
        let undo = "命令行是 local.rollback，只写 receipt，不写 target";
        let Some(entry) = self.released.first() else {
            return format!("{gone}，除非退回这一次（{undo}）");
        };
        let more = match self.released.len() {
            1 => "",
            _ => "，每条各收回一次",
        };
        format!(
            "{gone}。那里有允许使用的密钥（连接{}），所以不能直接退回这一次。想让它恢复：等文件又看得到，先取消密钥使用许可（命令行是 secret.revoke，target 填 {}，entry 填 {entry}{more}），再退回（{undo}），最后再允许一次",
            leaving::quoted(&self.released),
            self.target
        )
    }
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
        0 => Err(Code::NotFound.err("这份配置在那个位置没有 Continuo 写的内容")),
        _ => Err(Code::InvalidParams
            .err("那个文件里有好几处 Continuo 写的内容，请指明是哪一处（locator）")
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

/// What a request asks for: the fragment, the action if it names one, and what it is judged
/// among.
struct Requested {
    review: Review,
    action: Option<Action>,
    basis: Basis,
}

/// What the fragment a request names is judged among, before anything is known about it: a
/// place a landing left has nothing to do with where that landing may be now.
fn basis(ctx: &Ctx, inputs: &Inputs, ledger: &Ledger, params: &Value) -> Result<Basis> {
    let (Some(target), Some(path)) = (text(params, "target"), text(params, "path")) else {
        return Ok(Basis::Library);
    };
    let path = expand_path(ctx.env, path)?;
    let owned = inputs.writer.ownership()?;
    let behind = left::left(ledger, &owned, &inputs.host).into_iter();
    let locator = text(params, "locator");
    let named = |of: &Option<String>| locator.is_none() || of.as_deref() == locator;
    let place = behind
        .filter(|l| l.place.target.id == target)
        .find(|l| (l.regions.iter()).any(|(at, of)| *at == path && named(of)));
    let place = match place {
        Some(left) => left.place,
        None if inputs.leaving(ledger, target) => {
            return match leaving::unjudged(ctx.env, &ledger.landings[target]) {
                Some(why) => Err(why),
                None => Ok(Basis::Approved),
            }
        }
        None => return Ok(Basis::Library),
    };
    match leaving::unjudged(ctx.env, &place) {
        Some(why) => Err(why),
        None => Ok(Basis::Left(Box::new(place))),
    }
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
        let vault = crate::v2::secrets::publish::Vault::open(ctx.env)?;
        vault.require_member()?;
        vault.idle()?;
    }
    let mut basis = basis(ctx, &inputs, &ledger, params)?;
    basis.choose(ctx, &mut inputs, &ledger)?;
    let mut review = inputs.with(ctx, lock, |drift| addressed(ctx, drift, params))?;
    let landing = (inputs.pairs.iter()).find(|(_, t)| t.id == review.region.target);
    if let Some(stopped) = landing.and_then(|(i, _)| targets::stopped(ctx.env, i)) {
        return Err(inputs.host.refusal(&stopped));
    }
    let items = match &basis {
        Basis::Left(_) => Vec::new(),
        _ => waiting(&ledger, &review),
    };
    if !items.is_empty() && action == Some(Action::Restore) {
        basis = Basis::Approved;
        basis.choose(ctx, &mut inputs, &ledger)?;
        review = inputs.with(ctx, lock, |drift| addressed(ctx, drift, params))?;
    } else if !items.is_empty() && action.is_some() {
        // What was refused is not in the list of what waits.
        let waits = ledger
            .held
            .iter()
            .any(|h| items.contains(&h.key.to_string()));
        let (why, then) = match waits {
            true => (
                "知识库的新版本还在等你决定",
                "再接受或者不要（sync.held、sync.decide）",
            ),
            false => (
                "知识库的新版本你选了不要",
                "想要新版本，再让它重新问你一次（sync.held 的 declined、sync.unpin）",
            ),
        };
        return Err(Code::Blocked
            .err(format!("这一处{why}，现在只能恢复成批准的那份，没有做任何改动"))
            .details(json!({
                "items": items,
                "next": format!(
                    "先恢复（local.reclaim 的 restore），{then}。恢复会换掉你手改的内容，想留着先自己另存一份；恢复以前的整个文件会备份在 {}",
                    super::below_home(ctx.env.home(), &crate::v2::effective::texts::dir(ctx.env.paths()))
                ),
            })));
    }
    inputs
        .with(ctx, lock, |drift| {
            call(
                drift,
                Requested {
                    review,
                    action,
                    basis,
                },
            )
        })
        .map_err(|e| super::at_home(ctx.env.home(), ctx.env.probes().or_silent(e)))
}

fn required(action: Option<Action>) -> Result<Action> {
    action.ok_or_else(|| Code::InvalidParams.err("action must be reclaim, restore or unmanage"))
}

/// `local.reclaim_preview`: what `local.reclaim` would do for the same request, with what the
/// person's edit was. Without an action it is the edit alone, and there is nothing to run.
/// Nothing is written.
pub(super) fn reclaim_preview(ctx: &Ctx, params: &Value) -> Result<Value> {
    Writer::new(ctx.env.paths()).settled()?;
    if let Some(release) = released(ctx, params)? {
        // Nothing of it can be shown.
        let edit = json!({"edit": Shown::default()});
        if action(params)?.is_none() {
            return Ok(edit);
        }
        return Ok(json!({
            "binding": release.binding.digest()?,
            "effects": release.effects,
            "other_targets": [],
            "native": [],
            "source": [],
            "edit": edit["edit"],
        }));
    }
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

/// What a landing left where nobody can see it can only be let go of, and shown as such.
fn released(ctx: &Ctx, params: &Value) -> Result<Option<Release>> {
    match action(params)? {
        None | Some(Action::Unmanage) => leaving::release(ctx, params),
        Some(_) => Ok(None),
    }
}

fn check_shown(params: &Value, binding: &str) -> Result<()> {
    if text(params, "plan").is_some_and(|p| p != binding) {
        return Err(Code::PlanChanged.err("预览以后这处手改又变了，请重新预览"));
    }
    Ok(())
}

pub(super) fn reclaim_prepare(ctx: &Ctx, params: &Value) -> Result<Prepared> {
    if let Some(release) = released(ctx, params)? {
        required(action(params)?)?;
        check_shown(params, &release.binding.digest()?)?;
        return Ok(Prepared {
            binding: release.binding,
            effects: release.effects,
            summary: release.summary,
            details: Vec::new(),
            state: Box::new(LettingGo {
                target: release.target,
                changes: release.changes,
                released: release.released,
            }),
        });
    }
    let (preview, basis) = requested(ctx, params, |drift, asked| {
        let preview = drift.prepare(&asked.review, required(asked.action)?)?;
        Ok((preview, asked.basis))
    })?;
    check_shown(params, &preview.binding.digest()?)?;
    Ok(Prepared {
        binding: preview.binding,
        effects: preview.effects,
        summary: preview.summary,
        details: Vec::new(),
        state: Box::new(ReclaimPlan {
            review: preview.review,
            action: preview.action,
            basis,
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
        .ok_or_else(|| Code::NeedsLocalConfirmation.err("收回手改要在这台电脑上确认"))?;
    if let Some(going) = prepared.state.downcast_ref::<LettingGo>() {
        let receipt = Writer::new(ctx.env.paths()).apply(&tx.lock, &going.changes)?;
        return Ok(json!({
            "action": Action::Unmanage,
            "target": going.target,
            "commit": null,
            "receipt": receipt.map(|r| r.id),
            "next": going.next(),
        }));
    }
    let plan: ReclaimPlan = downcast(prepared)?;
    let ledger = effective_ops::ledger(ctx.env)?;
    // Putting right what an earlier tool wrote is how the landing goes on.
    let takeover = load_state(ctx.env.paths())?;
    let target = &plan.review.region.target;
    let paused = ledger.landings.get(target).is_some_and(|l| {
        Standing::of(&ledger, &takeover, target, &l.instance) == Standing::WrittenBack
    });
    let _by_hand = paused.then(|| tx.lock.by_hand());
    let mut inputs = Inputs::load(ctx)?;
    plan.basis.choose(ctx, &mut inputs, &ledger)?;
    let resolution = inputs.with(ctx, &tx.lock, |drift| {
        drift.apply(
            &plan.review,
            plan.action,
            &confirmation,
            Some(&inputs.active.state.repo),
        )
    })?;
    // The file as it was, with what was edited.
    let region = &plan.review.region;
    let mut written = resolution.receipt.iter().flat_map(|r| &r.entries);
    let backup = written
        .find(|e| e.path == region.path)
        .and_then(|e| inputs.writer.original(e))
        .map(|path| super::below_home(ctx.env.home(), &path));
    let mut out = json!({
        "action": plan.action,
        "target": region.target,
        "commit": resolution.commit,
        "receipt": resolution.receipt.as_ref().map(|r| &r.id),
        "backup": backup,
        "next": "收进来的内容已按这台电脑的规则写入，下一次同步才会推送",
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

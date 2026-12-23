//! `local.plan`, `local.apply` and `local.rollback` (A6): render the selected layout through
//! its adapter, materialize it against current bytes, and hand the exact change set to the
//! writer. The writer and the lock both come from `ServiceEnv::paths()`.
//!
//! D1 with C4: what this machine approved is the effective ledger. A landing the ledger does
//! not hold (new, or its root, agent or options changed) is a `LayoutChange` that needs a local
//! confirmation; `local.apply` records the landing in the ledger in the same writer
//! transaction; a target with frozen or pinned entries is decided through `sync.decide`, never
//! overwritten here; and a C4 round's receipt is undone with `sync.undo_apply`.
use super::{
    effective_ops::{self, SwitchOwner},
    import_ops::check_scope,
    repo_ops::{downcast, text},
    state::{active, trusted_staging},
    targets, Ctx, Prepared, Tx,
};
use crate::{
    v2::{
        adapter::{
            host::{AdapterHost, HostView},
            planner, transforms,
        },
        contract::{
            api::{Apply, Change, FileSummary, PlanPreview, Rollback},
            digest_json,
            error::Code,
            node_sha256,
            redact::redact,
            Changeset, Confirmation, ConfirmationBinding, EffectKind, FileChange, Fragment,
            NodeState, Ownership, Receipt, Recovery, ResolvedSkill, ResolvedTarget, ScopedView,
            SkillInstall,
        },
        drift::Drift,
        effective::{self, exec, held, Ledger, RecordKind},
        effects as fx,
        secrets::{
            grants,
            sealed::{Confidential, Reach},
        },
        writer::Writer,
    },
    Result,
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

/// The plan of the selected layout's only target, as `local.plan` shows it and `local.apply`
/// recomputes it.
struct NativePlan {
    preview: PlanPreview,
    binding: ConfirmationBinding,
    changes: Changeset,
    resolved: targets::Resolved,
    /// Commit the target was rendered from (`main`, which the worktree is checked out at).
    head: String,
    /// For each connection, the skill copies its `${skill_dir:}` references run (recorded in
    /// the landing, so the next C4 round sees the same version and does not freeze it again).
    bound: BTreeMap<String, Vec<effective::Bound>>,
    /// Held copies those references need that are not on this machine yet.
    copies: Vec<FileChange>,
    /// Rendered from the effective landing while C4 holds the worktree back: the ledger
    /// already records it, and the checkout must stay where the round left it.
    held_back: bool,
    /// Files whose permissions this apply tightens because they hold encrypted content.
    tightened: Vec<String>,
}

fn writer(ctx: &Ctx) -> Writer {
    Writer::new(ctx.env.paths())
}

/// What this library ever kept encrypted: never shown, and readable by the owner only.
fn confidential(ctx: &Ctx) -> Result<Confidential> {
    let state = active(ctx.env)?.state;
    Ok(Confidential::load(&trusted_staging(ctx.env, &state)))
}

/// `before` of a native binding: each path's current node digest plus its recorded ownership.
fn before_digest(changes: &Changeset, owned: &Ownership) -> Result<String> {
    let state: Vec<_> = changes
        .changes
        .iter()
        .map(|c| (&c.path, node_sha256(&c.before), owned.get(&c.path)))
        .collect();
    digest_json(&state)
}

/// Every native path must pass the physical check before it is written.
fn check_nodes(ctx: &Ctx, changes: &Changeset) -> Result<()> {
    for c in &changes.changes {
        ctx.env.check_path(&c.path)?;
        ctx.env.guard().verify_node(&c.path)?;
    }
    Ok(())
}

/// The addressed target of the selected layout, from reviewed library bytes only and checked
/// against this machine's choices (see `targets`).
fn reviewed_target(ctx: &Ctx, params: &Value) -> Result<Source> {
    if let Some(live) = targets::Live::load(ctx.env)? {
        return held_back_target(live, params);
    }
    let approved = targets::Approved::load(ctx.env)?;
    let view = approved.opened(ctx.env)?;
    let expansion = approved.expansion(ctx.env, &view)?;
    let id = targets::pick(&expansion, text(params, "target"))?;
    let resolved = targets::resolve(ctx.env, &view, &expansion, &id)?;
    Ok(Source {
        resolved,
        head: approved.head.clone(),
        live: None,
    })
}

/// What `local.plan` renders and where it comes from.
struct Source {
    resolved: targets::Resolved,
    head: String,
    /// While C4 holds the active worktree back: the landing rendered as the last round rendered
    /// it, and what its connections are bound to (review B N2).
    live: Option<(ResolvedTarget, BTreeMap<String, Vec<effective::Bound>>)>,
}

/// While C4 holds the active worktree back, a target is what this machine has live: its
/// effective landing. The plan then only restores what is approved; a landing the ledger does
/// not hold yet (new, or changed by a layout edit) waits for the decisions like the worktree.
fn held_back_target(live: targets::Live, params: &Value) -> Result<Source> {
    let landings = &live.back.ledger.landings;
    let id = match text(params, "target") {
        Some(id) => id.to_owned(),
        None => {
            let ids: Vec<&String> = landings.keys().collect();
            match ids.as_slice() {
                [only] => (*only).clone(),
                _ => {
                    return Err(Code::InvalidParams
                        .err("this machine has several targets; pass target")
                        .details(json!({"targets": ids})))
                }
            }
        }
    };
    let Some(landing) = landings.get(&id) else {
        return Err(live.back.refusal());
    };
    let shown = live
        .pairs
        .iter()
        .find(|(_, t)| t.id == id)
        .map(|(_, t)| t.clone())
        .ok_or_else(|| Code::Internal.err("an approved landing was not rendered"))?;
    Ok(Source {
        resolved: targets::Resolved {
            instance: landing.instance.clone(),
            target: landing.target.clone(),
        },
        head: live.back.head.clone(),
        live: Some((shown, landing.bound.clone())),
    })
}

/// A target this machine never wrote: a sync round can only have listed its entries as
/// waiting, there is no approved version to protect. One that was written and then rolled
/// back, given up or undone has a receipt, a landing or a pin, and keeps asking entry by entry.
fn never_written(ledger: &Ledger, receipts: &[Receipt], target: &str) -> bool {
    !ledger.landings.contains_key(target)
        && ledger.pins.iter().all(|p| p.key.target != target)
        && ledger
            .held
            .iter()
            .filter(|h| h.key.target == target)
            .all(|h| h.base.is_none())
        && !receipts.iter().any(|r| reads(r, target))
}

/// C4 keeps every entry of this target that waits for a decision, or that this machine undid;
/// writing the target here would overwrite them. The first write of a target is let through:
/// `local.apply` confirms the whole target as a layout change, with every effect it has.
fn refuse_waiting(ledger: &Ledger, writer: &Writer, target: &str) -> Result<()> {
    let waiting = ledger.waiting(Some(target));
    if waiting.is_empty() || never_written(ledger, &writer.receipts()?, target) {
        return Ok(());
    }
    Err(Code::Blocked
        .err("changes for this target wait for a decision on this machine; nothing is written")
        .details(json!({
            "items": waiting,
            "next": "list them with sync.held and accept or revoke each with sync.decide",
        })))
}

/// Whether the ledger holds this landing as it resolves now (same agent, root, profile, layout
/// target and options). Anything else is a new landing for this machine.
fn approved_landing(ledger: &Ledger, resolved: &targets::Resolved) -> Result<bool> {
    Ok(match ledger.landings.get(&resolved.target.id) {
        Some(l) => {
            effective::identity(&l.instance, &l.target)?
                == effective::identity(&resolved.instance, &resolved.target)?
        }
        None => false,
    })
}

/// The ledger after `local.apply` of `resolved` at `head`: the landing with every entry
/// approved at that commit. `None` when nothing changes, so a second apply writes nothing.
fn recorded(
    ctx: &Ctx,
    resolved: &targets::Resolved,
    head: &str,
    bound: &BTreeMap<String, Vec<effective::Bound>>,
) -> Result<Option<FileChange>> {
    let paths = ctx.env.paths();
    let loaded = Ledger::load(paths, &writer(ctx))?;
    let mut next = loaded.ledger.clone();
    let commits = effective::items(&resolved.target)
        .keys()
        .map(|(slot, id)| (effective::slot_key(*slot, id), head.to_owned()))
        .collect();
    next.landings.insert(
        resolved.target.id.clone(),
        effective::Landing {
            instance: resolved.instance.clone(),
            target: resolved.target.clone(),
            commits,
            bound: bound.clone(),
        },
    );
    next.applied = Some(head.to_owned());
    next.checkout = Some(head.to_owned());
    // Only the first write of a target gets here with entries still waiting (`refuse_waiting`):
    // the person confirmed all of them with it.
    next.held.retain(|h| h.key.target != resolved.target.id);
    if next == loaded.ledger {
        return Ok(None);
    }
    Ok(Some(next.change(paths, &loaded.node)?))
}

/// Entries that are never read from the worktree are served from verified local copies (C4
/// `held`): skills installed as copies, and encrypted on-demand notes, whose text exists on
/// disk only there. Points `target` at them and returns the copies still to write.
fn serve_copies(ctx: &Ctx, target: &mut ResolvedTarget, head: &str) -> Result<Vec<FileChange>> {
    let paths = ctx.env.paths();
    let root = held::root(paths);
    let state = active(ctx.env)?.state;
    let staging = trusted_staging(ctx.env, &state);
    let mut changes = Vec::new();
    for skill in &mut target.skills {
        if skill.install == SkillInstall::Copy {
            let copy = held::skill(paths, &staging, head, skill)?;
            skill.source = copy.path;
            changes.extend(copy.changes);
        }
    }
    for note in &mut target.on_demand {
        if note.path.starts_with(&root) {
            let copy = held::note(paths, &staging, head, note)?;
            note.path = copy.path;
            changes.extend(copy.changes);
        }
    }
    Ok(changes)
}

/// `${skill_dir:ID}` in a connection runs the approved held copy of skill `ID` from `head`,
/// never the worktree (C4 `exec`, the same expansion as a round and a takeover). Returns the
/// target to render, what each connection is bound to, and the copies still to write. A
/// reference to a skill this target does not install is refused.
#[allow(clippy::type_complexity)]
fn bind_skill_dirs(
    ctx: &Ctx,
    target: &ResolvedTarget,
    head: &str,
) -> Result<(
    ResolvedTarget,
    BTreeMap<String, Vec<effective::Bound>>,
    Vec<FileChange>,
)> {
    let mut rendered = target.clone();
    let mut bound = BTreeMap::new();
    let mut copies = BTreeMap::new();
    if target
        .mcp
        .iter()
        .all(|m| fx::skill_dir_ids(&m.fields).is_empty())
    {
        return Ok((rendered, bound, Vec::new()));
    }
    let state = active(ctx.env)?.state;
    let staging = trusted_staging(ctx.env, &state);
    let paths = ctx.env.paths();
    for m in &mut rendered.mcp {
        let mut list = Vec::new();
        for id in fx::skill_dir_ids(&m.fields) {
            let skill = target.skills.iter().find(|s| s.id == id).ok_or_else(|| {
                Code::Blocked
                    .err("a connection names a skill this target does not install; nothing is written")
                    .details(json!({"mcp": m.id, "skill": id}))
            })?;
            list.push(effective::Bound {
                skill: skill.clone(),
                commit: head.to_owned(),
            });
        }
        if list.is_empty() {
            continue;
        }
        exec::expand(&mut m.fields, &mut |sid| {
            let b = list
                .iter()
                .find(|b| b.skill.id == sid)
                .ok_or_else(|| Code::Blocked.err("unbound ${skill_dir:}"))?;
            let copy = held::skill(paths, &staging, &b.commit, &b.skill)?;
            for c in copy.changes {
                copies.insert(c.path.clone(), c);
            }
            Ok(copy.path)
        })?;
        bound.insert(m.id.clone(), list);
    }
    Ok((rendered, bound, copies.into_values().collect()))
}

/// B8: a fragment or copy the person unmanaged on this machine stays out of every plan until
/// rollback or a new approved takeover. Reads the writer's receipts under the transaction lock
/// (the service's during the second `prepare`, a short one of its own otherwise).
fn exclude_unmanaged(
    ctx: &Ctx,
    resolved: &targets::Resolved,
    plan: &mut crate::v2::contract::Plan,
    copies: &mut [ResolvedSkill],
) -> Result<()> {
    let own;
    let lock = match ctx.lock {
        Some(lock) => lock,
        None => {
            own = ctx.env.lock()?;
            &own
        }
    };
    let state = active(ctx.env)?.state;
    let host = AdapterHost::new(ctx.env.home());
    let writer = writer(ctx);
    let staging = trusted_staging(ctx.env, &state);
    let pairs = [(resolved.instance.clone(), resolved.target.clone())];
    let drift = Drift {
        host: &host,
        writer: &writer,
        staging: &staging,
        targets: &pairs,
        lock,
    };
    drift.exclude_unmanaged(plan, copies)
}

/// Every file the plan would write must still be readable by the next plan (the same limit as
/// every read view), or a second apply could never prove it has nothing to do.
fn check_readable(changes: &Changeset) -> Result<()> {
    for c in &changes.changes {
        if let Some(NodeState::File { content, .. }) = &c.after {
            if content.len() as u64 > ScopedView::DEFAULT_LIMIT {
                return Err(Code::TooLarge
                    .err("the rendered file would be larger than this machine reads back; nothing was written")
                    .details(json!({"limit": ScopedView::DEFAULT_LIMIT, "size": content.len()})));
            }
        }
    }
    Ok(())
}

/// A note whose text is still in the file outside the managed block is read twice by the
/// agent until takeover (C5) replaces the original with the block. Only text outside the block
/// counts: the markers and the block's own copy never do.
fn duplicate_steps(target: &ResolvedTarget, changes: &Changeset) -> Vec<String> {
    use transforms::marked::{splice, END, START};
    let mut steps = Vec::new();
    for c in &changes.changes {
        let Some(NodeState::File { content, .. }) = &c.after else {
            continue;
        };
        let Ok(text) = std::str::from_utf8(content) else {
            continue;
        };
        let Ok(outside) = splice(Some(text), START, END, None) else {
            continue;
        };
        for note in &target.always {
            let body = note.body.trim();
            if !body.is_empty() && outside.contains(body) {
                steps.push(format!(
                    "原文仍在，接管前会出现重复: the original text of note {} is still in {} outside the managed block, so the agent reads it twice until takeover (C5)",
                    note.id,
                    c.path.display()
                ));
            }
        }
    }
    steps
}

fn native_plan(ctx: &Ctx, params: &Value) -> Result<NativePlan> {
    let env = ctx.env;
    let source = reviewed_target(ctx, params)?;
    let (mut resolved, head) = (source.resolved, source.head);
    let ledger = effective_ops::ledger(env)?;
    let held_back = source.live.is_some();
    // A held-back landing keeps waiting entries at their approved versions, as C4 does; only a
    // render from `main` would overwrite them.
    if !held_back {
        refuse_waiting(&ledger, &writer(ctx), &resolved.target.id)?;
    }
    let (shown, bound, copies) = match source.live {
        Some((shown, bound)) => (shown, bound, Vec::new()),
        None => {
            let mut copies = serve_copies(ctx, &mut resolved.target, &head)?;
            let (shown, bound, more) = bind_skill_dirs(ctx, &resolved.target, &head)?;
            // The same version may be installed as a copy and run by a connection.
            copies.extend(more);
            let mut seen = BTreeSet::new();
            copies.retain(|c| seen.insert(c.path.clone()));
            (shown, bound, copies)
        }
    };
    // B3: the host filters target options and swaps secret references for handles before the
    // adapter sees anything, and refuses operations outside the declared write scope.
    let rendered = AdapterHost::new(env.home()).render(&resolved.instance, &shown)?;
    let mut plan = rendered.plan;
    let mut skills = shown.skills.clone();
    exclude_unmanaged(ctx, &resolved, &mut plan, &mut skills)?;
    let target = resolved.target.clone();
    if plan.blocked() {
        let items: Vec<_> = plan
            .degradations
            .iter()
            .filter(|d| d.support == crate::v2::contract::Support::Blocked)
            .map(|d| serde_json::json!({"item": d.item, "reason": d.reason}))
            .collect();
        return Err(Code::Blocked
            .err("the plan contains a blocked item; nothing will be written")
            .details(serde_json::json!({"blocked": items})));
    }
    let scope = rendered.scope;
    for s in &scope.write {
        check_scope(env, s)?;
    }
    planner::expand_copies(
        &mut plan,
        &skills,
        &scope.write,
        &held::sources(&skills, &copies)?,
    )?;
    let view = HostView::open(&scope.write, &scope.fields)?;
    let mut changes = transforms::changeset(&plan, &scope.write, view.materializer())?;
    check_nodes(ctx, &changes)?;
    check_readable(&changes)?;
    let owned = writer(ctx).ownership()?;
    // A managed region edited by hand, removed by hand, or present without a record on this
    // machine is never overwritten.
    transforms::check_owned(&plan, &changes, &owned)?;
    crate::v2::secrets::grants::preserve(&ledger, &target.id, &plan, &mut changes, |_| false)?;
    let confidential = confidential(ctx)?;
    let tightened = confidential.tighten(&mut changes, &owned, Reach::All);
    // Only what this apply moves is shown and confirmed: a plan whose files are all unchanged
    // writes nothing and asks nothing (review B M4).
    let mut effects = transforms::moving_effects(&plan.effects, &changes, &owned);
    effects.extend(transforms::derive_effects(&changes, &owned));
    effects.extend(transforms::fragment_effects(&changes, &owned));
    if !approved_landing(&ledger, &resolved)? {
        effects.push(
            EffectKind::LayoutChange,
            Some(target.home.display().to_string()),
            format!(
                "target {} is new on this machine, or its root, agent or options changed",
                target.id
            ),
        );
    }
    let mut effects = effects.dedup();
    confidential.screen(&mut effects);
    let mut manual_steps = plan.manual_steps;
    manual_steps.extend(tightened.iter().cloned());
    manual_steps.extend(duplicate_steps(&target, &changes));
    if held_back {
        manual_steps.push(
            "changes wait for a decision on this machine (sync.held, sync.decide), so this plan renders what this machine approved; library and layout changes made since apply after them".into(),
        );
    }
    let binding = ConfirmationBinding::new(
        "local.apply",
        vec![target.id.clone()],
        before_digest(&changes, &owned)?,
        target.digest()?,
        changes.digest()?,
    );
    let preview = PlanPreview {
        layout: target.layout.clone(),
        targets: vec![target.id.clone()],
        binding: binding.digest()?,
        tier: effects.tier(),
        effects,
        degradations: plan.degradations,
        budget: plan.budget,
        manual_steps,
        files: summaries(&changes, &owned, &confidential),
    };
    Ok(NativePlan {
        tightened,
        preview,
        binding,
        changes,
        resolved,
        head,
        bound,
        copies,
        held_back,
    })
}

pub(super) fn plan(ctx: &Ctx, params: &Value) -> Result<Value> {
    Ok(serde_json::to_value(native_plan(ctx, params)?.preview)?)
}

struct WritePlan {
    changes: Changeset,
    files: Vec<FileSummary>,
    reverts: Option<String>,
}

fn summary_lines(files: &[FileSummary]) -> Vec<String> {
    files
        .iter()
        .filter(|f| f.change != Change::Unchanged)
        .map(|f| {
            let verb = match f.change {
                Change::Create => "create",
                Change::Modify => "modify",
                Change::Remove => "remove",
                Change::Unchanged => "keep",
            };
            format!("{verb} {}", f.path.display())
        })
        .collect()
}

pub(super) fn apply_prepare(ctx: &Ctx, params: &Value) -> Result<Prepared> {
    let planned = native_plan(ctx, params)?;
    if text(params, "plan").is_some_and(|p| p != planned.preview.binding) {
        return Err(Code::PlanChanged.err("the plan changed since it was previewed; preview again"));
    }
    let mut summary = summary_lines(&planned.preview.files);
    summary.extend(planned.tightened);
    let live = effective_ops::ledger(ctx.env)?;
    let prior = live.landings.get(&planned.resolved.target.id);
    for m in &planned.resolved.target.mcp {
        let old = prior.and_then(|p| p.target.mcp.iter().find(|old| old.id == m.id));
        if old != Some(m) {
            crate::v2::secrets::grants::describe(&mut summary, old, Some(m));
        }
    }
    // C4 tiers replace the batch-1 refusal: effects are confirmed on this machine (callers
    // that cannot confirm get `needs_local_confirmation`; `unknown` pauses).
    // Held copies and the ledger are Continuo's bookkeeping, written in the same batch.
    let mut changes = planned.changes;
    changes.changes.extend(planned.copies);
    // Held back: the landing is the ledger's own, and the checkout stays where the round left it.
    let record = if planned.held_back {
        None
    } else {
        recorded(ctx, &planned.resolved, &planned.head, &planned.bound)?
    };
    if let Some(ledger) = record {
        changes.changes.push(ledger);
    }
    Ok(Prepared {
        binding: planned.binding,
        effects: planned.preview.effects,
        summary,
        state: Box::new(WritePlan {
            changes,
            files: planned.preview.files,
            reverts: None,
        }),
    })
}

fn recovery(tx: &Tx) -> Option<Recovery> {
    (tx.writer.action != Recovery::None).then(|| tx.writer.action.clone())
}

pub(super) fn apply_commit(
    ctx: &Ctx,
    tx: Tx,
    prepared: Prepared,
    _: Option<Confirmation>,
) -> Result<Value> {
    let plan: WritePlan = downcast(prepared)?;
    let receipt = writer(ctx).apply(&tx.lock, &plan.changes)?;
    // Native files only: the ledger node and held copies are bookkeeping.
    let config = ctx.env.paths().config_dir();
    Ok(serde_json::to_value(Apply {
        writes: receipt.as_ref().map_or(0, |r| {
            r.entries
                .iter()
                .filter(|e| e.written && !e.path.starts_with(config))
                .count()
        }),
        receipt: receipt.map(|r| r.id),
        files: plan.files,
        recovery: recovery(&tx),
    })?)
}

/// When receipt `id` recorded landings in the effective ledger and a later write rewrote the
/// ledger since, the ledger as it is now with only those landings back at their state before
/// `id` (`Some(None)` when that is already the case). Held entries, pins, records and the
/// applied commit stay: they belong to the later rounds and keep asking first. `None` when the
/// ledger is still the one `id` wrote, so the plain inverse restores it.
fn rebased_ledger(ctx: &Ctx, writer: &Writer, id: &str) -> Result<Option<Option<FileChange>>> {
    let paths = ctx.env.paths();
    let path = effective::ledger_path(paths);
    let receipts = writer.receipts()?;
    let Some(at) = receipts.iter().position(|r| r.id == id) else {
        return Ok(None);
    };
    let Some(entry) = receipts[at]
        .entries
        .iter()
        .find(|e| e.written && e.path == path)
    else {
        return Ok(None);
    };
    let loaded = Ledger::load(paths, writer)?;
    if loaded.node.as_ref().map(NodeState::sha256) == entry.after {
        return Ok(None);
    }
    // What `id` wrote is what the next ledger write backed up.
    let next = receipts[at + 1..]
        .iter()
        .find(|r| r.entries.iter().any(|e| e.written && e.path == path))
        .ok_or_else(|| Code::Internal.err("the effective ledger changed without a receipt"))?;
    let wrote = writer.backed_up(&next.id, &path)?;
    if wrote.as_ref().map(NodeState::sha256) != entry.after {
        return Err(Code::ExternalChange.err(
            "the effective ledger history does not match this apply; nothing was rolled back",
        ));
    }
    let before = Ledger::parse(&writer.backed_up(id, &path)?)?;
    let after = Ledger::parse(&wrote)?;
    let mut rebased = loaded.ledger.clone();
    let targets: BTreeSet<&String> = before
        .landings
        .keys()
        .chain(after.landings.keys())
        .collect();
    for t in targets {
        if before.landings.get(t) == after.landings.get(t) {
            continue;
        }
        match before.landings.get(t) {
            Some(landing) => rebased.landings.insert(t.clone(), landing.clone()),
            None => rebased.landings.remove(t),
        };
    }
    if rebased == loaded.ledger {
        return Ok(Some(None));
    }
    Ok(Some(Some(rebased.change(paths, &loaded.node)?)))
}

/// Newest receipt that wrote native bytes, is not itself a rollback and was not rolled back;
/// limited to `target` when given.
/// C2's first encryption removes the plaintext originals from the active tree through the same
/// writer. That receipt is never an ordinary rollback: restoring it would put the plaintext back
/// next to its ciphertext. Native rollback only reverts receipts outside the library.
fn touches_library(receipt: &Receipt, repo: &Path) -> bool {
    receipt.entries.iter().any(|e| e.path.starts_with(repo))
}

/// Continuo's own bookkeeping (the effective ledger alone, held copies under `out/held/`) is
/// not an agent's configuration and is never restored by a native rollback.
fn internal(receipt: &Receipt, config: &Path) -> bool {
    receipt.entries.iter().all(|e| e.path.starts_with(config))
}

fn reads(receipt: &Receipt, target: &str) -> bool {
    receipt
        .entries
        .iter()
        .flat_map(|e| &e.fragments)
        .any(|f| f.readers.iter().any(|reader| reader == target))
}

/// Receipts a rollback may revert, newest first: they wrote native bytes, are not themselves
/// rollbacks, were not rolled back, and are neither library nor bookkeeping writes.
fn candidates<'a>(
    receipts: &'a [Receipt],
    repo: &'a Path,
    config: &'a Path,
) -> impl Iterator<Item = &'a Receipt> + 'a {
    let reverted: BTreeSet<&str> = receipts
        .iter()
        .filter_map(|r| r.reverts.as_deref())
        .collect();
    receipts.iter().rev().filter(move |r| {
        r.writes > 0
            && r.reverts.is_none()
            && !reverted.contains(r.id.as_str())
            && !touches_library(r, repo)
            && !internal(r, config)
    })
}

#[cfg(test)]
fn latest_rollbackable(
    receipts: &[Receipt],
    target: Option<&str>,
    repo: &Path,
    config: &Path,
) -> Result<String> {
    candidates(receipts, repo, config)
        .find(|r| target.is_none_or(|t| reads(r, t)))
        .map(|r| r.id.clone())
        .ok_or_else(|| Code::NotFound.err("nothing to roll back"))
}

/// A C4 round's receipt is undone as its apply record (`sync.undo_apply`): restoring its bytes
/// here would bypass the record and the pins, and move the ledger back with them.
fn undo_round(ctx: &Ctx, record: &str) -> Result<Prepared> {
    if record.is_empty() {
        return Err(Code::NotFound
            .err("that receipt is a sync round that applied no entries; nothing to undo"));
    }
    effective_ops::undo_record(ctx, record)
}

pub(super) fn rollback_prepare(ctx: &Ctx, params: &Value) -> Result<Prepared> {
    let repo = active(ctx.env)?.state.repo;
    let config = ctx.env.paths().config_dir().to_path_buf();
    let writer = writer(ctx);
    let target = text(params, "target");
    let id = match text(params, "receipt") {
        // A named receipt must belong wholly to the named target.
        Some(id) => {
            let receipts = writer.receipts()?;
            if let Some(r) = receipts.iter().find(|r| r.id == id) {
                if touches_library(r, &repo) {
                    return Err(Code::NotFound.err(
                        "that receipt belongs to the library, not to an agent's native files",
                    ));
                }
                if internal(r, &config) {
                    return Err(Code::NotFound
                        .err("that receipt is Continuo's own bookkeeping, not an agent's files"));
                }
                match effective_ops::record_of_receipt(ctx.env, &r.changeset)? {
                    Some(SwitchOwner::Round(record)) => return undo_round(ctx, &record),
                    Some(SwitchOwner::Takeover) => {
                        return Err(Code::NotFound.err(
                            "that receipt is a takeover; revert the whole batch with local.takeover_revert",
                        ))
                    }
                    None => {}
                }
            }
            if let Some(t) = target {
                let owned = receipts.iter().find(|r| r.id == id).is_some_and(|r| {
                    let mut readers = r
                        .entries
                        .iter()
                        .flat_map(|e| &e.fragments)
                        .flat_map(|f| &f.readers)
                        .peekable();
                    readers.peek().is_some() && readers.all(|reader| reader == t)
                });
                if !owned {
                    return Err(Code::NotFound.err("that receipt does not belong to that target"));
                }
            }
            id.to_owned()
        }
        None => {
            let receipts = writer.receipts()?;
            let ledger = effective_ops::ledger(ctx.env)?;
            let mut chosen = None;
            for r in candidates(&receipts, &repo, &config) {
                match effective_ops::record_of_receipt(ctx.env, &r.changeset)? {
                    // A takeover is reverted as a whole batch, never one receipt at a time.
                    Some(SwitchOwner::Takeover) => {}
                    // The newest live C4 record for this target is undone as a record.
                    Some(SwitchOwner::Round(record)) => {
                        let live = ledger.record(&record).is_some_and(|rec| {
                            rec.kind != RecordKind::Undo
                                && rec.undo.is_none()
                                && target
                                    .is_none_or(|t| rec.changes.iter().any(|c| c.key.target == t))
                        });
                        if live {
                            return undo_round(ctx, &record);
                        }
                    }
                    None => {
                        if target.is_none_or(|t| reads(r, t)) {
                            chosen = Some(r.id.clone());
                            break;
                        }
                    }
                }
            }
            chosen.ok_or_else(|| Code::NotFound.err("nothing to roll back"))?
        }
    };
    // C3: a rollback never brings back an old native secret value; connections whose grant
    // changed are rebuilt from the verified earlier source, or the rollback pauses. Held copies
    // stay: they are content-addressed, may serve later landings, and a removed copy would
    // leave its directory behind for the next verification to refuse.
    let copies = held::root(ctx.env.paths());
    let changes = match rebased_ledger(ctx, &writer, &id)? {
        None => grants::rollback_plan_except(ctx.env, &id, &|p| p.starts_with(&copies))?,
        // Later C4 rounds, decisions or undos rewrote the ledger since this apply: its node
        // stays too, and only the landings this apply recorded go back to what they were
        // before it.
        Some(ledger) => {
            let path = effective::ledger_path(ctx.env.paths());
            let mut plan = grants::rollback_plan_except(ctx.env, &id, &|p| {
                p == path || p.starts_with(&copies)
            })?;
            plan.changes.extend(ledger);
            plan
        }
    };
    check_nodes(ctx, &changes)?;
    let owned = writer.ownership()?;
    if changes.is_noop() && !changes.ownership_changed(&owned) {
        return Err(Code::NotFound.err("nothing to roll back"));
    }
    // A rollback restores recorded bytes; it is authorized by its real effects (a deletion of a
    // file the apply created needs local confirmation).
    let effects = transforms::derive_effects(&changes, &owned);
    // The ledger node an apply recorded is reverted with it, but it is bookkeeping, not a file
    // of the agent's.
    let config = ctx.env.paths().config_dir();
    let mut files = summaries(&changes, &owned, &confidential(ctx)?);
    files.retain(|f| !f.path.starts_with(config));
    Ok(Prepared {
        binding: ConfirmationBinding::new(
            "local.rollback",
            vec![id.clone()],
            before_digest(&changes, &owned)?,
            id.clone(),
            changes.digest()?,
        ),
        effects,
        summary: summary_lines(&files),
        state: Box::new(WritePlan {
            changes,
            files,
            reverts: Some(id),
        }),
    })
}

pub(super) fn rollback_commit(
    ctx: &Ctx,
    tx: Tx,
    prepared: Prepared,
    confirmation: Option<Confirmation>,
) -> Result<Value> {
    if effective_ops::is_undo(&prepared) {
        return effective_ops::undo_commit(ctx, tx, prepared, confirmation);
    }
    let plan: WritePlan = downcast(prepared)?;
    let receipt = writer(ctx)
        .apply(&tx.lock, &plan.changes)?
        .ok_or_else(|| Code::Internal.err("the rollback wrote nothing"))?;
    let config = ctx.env.paths().config_dir();
    Ok(serde_json::to_value(Rollback {
        writes: receipt
            .entries
            .iter()
            .filter(|e| e.written && !e.path.starts_with(config))
            .count(),
        receipt: receipt.id,
        reverted: plan.reverts.unwrap_or_default(),
        files: plan.files,
    })?)
}

// Structured files can contain account data and credentials anywhere, including on the
// same line as a managed key. Compare ownership records only, including the *old* records
// when rolling back the first write (there may be no fragments left afterwards).
fn managed_keys(before: &[Fragment], after: &[Fragment]) -> Option<String> {
    let keys: BTreeSet<_> = before
        .iter()
        .chain(after)
        .filter_map(|f| f.locator.as_deref())
        .filter(|p| p.starts_with('/'))
        .collect();
    let mut lines = String::new();
    for key in keys {
        let digest = |fragments: &[Fragment]| {
            fragments
                .iter()
                .find(|f| f.locator.as_deref() == Some(key))
                .and_then(|f| f.sha256.clone())
        };
        let (old, new) = (digest(before), digest(after));
        if old != new {
            let mark = match (old, new) {
                (None, _) => '+',
                (_, None) => '-',
                _ => '~',
            };
            lines.push_str(&format!("{mark} {}\n", redact(key)));
        }
    }
    (!lines.is_empty()).then_some(lines)
}

fn summaries(
    changes: &Changeset,
    owned: &Ownership,
    confidential: &Confidential,
) -> Vec<FileSummary> {
    changes
        .changes
        .iter()
        .map(|c| FileSummary {
            path: c.path.clone(),
            locator: c
                .fragments
                .first()
                .and_then(|f| f.locator.as_deref())
                .map(redact),
            change: match (&c.before, &c.after) {
                _ if c.is_noop() => Change::Unchanged,
                (None, _) => Change::Create,
                (_, None) => Change::Remove,
                _ => Change::Modify,
            },
            before: node_sha256(&c.before),
            after: node_sha256(&c.after),
            diff: if c.is_noop() {
                None
            } else {
                let previous = owned.get(&c.path).map(Vec::as_slice).unwrap_or_default();
                if previous
                    .iter()
                    .chain(&c.fragments)
                    .any(|f| f.locator.as_deref().is_some_and(|p| p.starts_with('/')))
                {
                    managed_keys(previous, &c.fragments)
                } else if confidential.conceals(c, previous) {
                    None
                } else {
                    diff(c.before.as_ref(), c.after.as_ref(), &c.path)
                }
            },
        })
        .collect()
}

/// Text of a file node; `Some("")` for an absent node; `None` when the node is not text.
fn text_of(node: Option<&NodeState>) -> Option<&str> {
    match node {
        None => Some(""),
        Some(NodeState::File { content, .. }) => std::str::from_utf8(content).ok(),
        Some(_) => None,
    }
}

/// Largest edit table the line diff builds (lines before × lines after).
const DIFF_CELLS: usize = 4_000_000;
const CONTEXT: usize = 3;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Line {
    Same(usize, usize),
    Del(usize),
    Add(usize),
}

/// Unified diff of two text nodes, passed through `redact`. `None` for non-text or very large
/// inputs.
fn diff(
    before: Option<&NodeState>,
    after: Option<&NodeState>,
    path: &std::path::Path,
) -> Option<String> {
    let (old, new) = (text_of(before)?, text_of(after)?);
    let a: Vec<&str> = old.split_inclusive('\n').collect();
    let b: Vec<&str> = new.split_inclusive('\n').collect();
    if (a.len() + 1).saturating_mul(b.len() + 1) > DIFF_CELLS {
        return None;
    }
    // Longest common subsequence from the end, then walk forward.
    let width = b.len() + 1;
    let mut lcs = vec![0u32; (a.len() + 1) * width];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            lcs[i * width + j] = if a[i] == b[j] {
                lcs[(i + 1) * width + j + 1] + 1
            } else {
                lcs[(i + 1) * width + j].max(lcs[i * width + j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut lines = Vec::new();
    while i < a.len() || j < b.len() {
        if i < a.len() && j < b.len() && a[i] == b[j] {
            lines.push(Line::Same(i, j));
            i += 1;
            j += 1;
        } else if j < b.len()
            && (i == a.len() || lcs[i * width + j + 1] >= lcs[(i + 1) * width + j])
        {
            lines.push(Line::Add(j));
            j += 1;
        } else {
            lines.push(Line::Del(i));
            i += 1;
        }
    }
    let name = path.display();
    let mut out = format!("--- a{name}\n+++ b{name}\n");
    let changed: Vec<usize> = (0..lines.len())
        .filter(|&k| !matches!(lines[k], Line::Same(..)))
        .collect();
    let mut k = 0;
    while k < changed.len() {
        let start = changed[k].saturating_sub(CONTEXT);
        let mut end = changed[k];
        while k < changed.len() && changed[k] <= end + 2 * CONTEXT + 1 {
            end = changed[k];
            k += 1;
        }
        let end = (end + CONTEXT + 1).min(lines.len());
        let hunk = &lines[start..end];
        let (old_start, new_start) = position(&lines[..start]);
        let old_len = hunk.iter().filter(|l| !matches!(l, Line::Add(_))).count();
        let new_len = hunk.iter().filter(|l| !matches!(l, Line::Del(_))).count();
        out.push_str(&format!(
            "@@ -{},{old_len} +{},{new_len} @@\n",
            old_start + usize::from(old_len > 0),
            new_start + usize::from(new_len > 0)
        ));
        for line in hunk {
            let (mark, body) = match *line {
                Line::Same(x, _) => (' ', a[x]),
                Line::Del(x) => ('-', a[x]),
                Line::Add(y) => ('+', b[y]),
            };
            out.push(mark);
            out.push_str(body);
            if !body.ends_with('\n') {
                out.push_str("\n\\ No newline at end of file\n");
            }
        }
    }
    Some(redact(&out))
}

/// Lines of the old and new text before a hunk.
fn position(before: &[Line]) -> (usize, usize) {
    before.iter().fold((0, 0), |(o, n), l| match l {
        Line::Same(..) => (o + 1, n + 1),
        Line::Del(_) => (o + 1, n),
        Line::Add(_) => (o, n + 1),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn structured_summary_and_first_rollback_only_show_changed_keys() {
        let path = std::path::PathBuf::from("config.json");
        let old = NodeState::file(br#"{"oauthAccount":"account-canary","mcpServers":{"sibling":"Bearer imaginary-value-1234567890"}}"#);
        let new = NodeState::file(br#"{"oauthAccount":"account-canary","mcpServers":{"sibling":"Bearer imaginary-value-1234567890","new":"private-field"}}"#);
        let fragment = Fragment {
            locator: Some("/mcpServers/new".into()),
            sha256: Some("new".into()),
            readers: vec![],
            sources: vec![],
        };
        let mut changes = Changeset {
            changes: vec![FileChange {
                path: path.clone(),
                before: Some(old),
                after: Some(new),
                fragments: vec![fragment.clone()],
            }],
            reverts: None,
        };
        let mut owned = Ownership::new();
        for sign in ["+", "~", "-"] {
            let files = summaries(&changes, &owned, &Confidential::default());
            assert_eq!(
                files[0].diff.as_deref().unwrap().trim(),
                format!("{sign} /mcpServers/new")
            );
            let output = serde_json::to_string(&files).unwrap();
            for marker in [
                "account-canary",
                "oauthAccount",
                "sibling",
                "imaginary-value",
                "private-field",
            ] {
                assert!(!output.contains(marker));
            }
            owned.insert(path.clone(), changes.changes[0].fragments.clone());
            if sign == "+" {
                changes.changes[0].fragments[0].sha256 = Some("changed".into());
            } else {
                let c = &mut changes.changes[0];
                std::mem::swap(&mut c.before, &mut c.after);
                c.fragments.clear();
                changes.reverts = Some("initial".into());
            }
        }
    }

    #[test]
    fn the_first_encryption_cleanup_is_never_an_ordinary_rollback() {
        use crate::v2::contract::ReceiptEntry;
        let receipt = |id: &str, path: &str| Receipt {
            id: id.into(),
            changeset: id.into(),
            writes: 1,
            entries: vec![ReceiptEntry {
                path: path.into(),
                before: Some("plain".into()),
                after: None,
                backup: None,
                baseline: None,
                written: true,
                fragments: vec![],
            }],
            reverts: None,
        };
        let repo = Path::new("/lab/library");
        let config = Path::new("/lab/home/.config/continuo");
        let native = receipt("native", "/lab/home/.claude/CLAUDE.md");
        let held = receipt("held", "/lab/home/.config/continuo/out/held/x/y/run.sh");
        let cleanup = receipt("cleanup", "/lab/library/notes/paper.md");
        let receipts = [native, held, cleanup];
        assert_eq!(
            latest_rollbackable(&receipts, None, repo, config).unwrap(),
            "native",
            "neither the library cleanup nor Continuo's own held copy is rolled back"
        );
        let e = latest_rollbackable(&receipts[1..], None, repo, config).unwrap_err();
        assert_eq!(e.code, "not_found");
        assert!(touches_library(&receipts[2], repo));
        assert!(!touches_library(&receipts[1], repo));
        assert!(!touches_library(&receipts[0], repo));
    }
}

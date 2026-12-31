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
    beside,
    effective_ops::{self, SwitchOwner},
    handlers,
    import_ops::check_scope,
    installs::{self, Shared},
    later::{self, Back},
    leaving::{self, Applying},
    onlookers, own_places,
    releases::Releases,
    repo_ops::{downcast, text},
    retention,
    shared::{self, Kept, Settled},
    state::{active, trusted_staging},
    takeover_ops, targets, Ctx, Prepared, ServiceEnv, Tx,
};
use crate::{
    v2::{
        adapter::{
            host::{read_by, readers, AdapterHost, HostView},
            onlookers::{alters, effect, Ahead, Onlooker, Told},
            planner::{
                self,
                own::{self, Own},
                retire::{retire, Retired, Users},
            },
            transforms::{self, swap},
        },
        contract::{
            api::{Apply, Change, FileSummary, KeptPackage, PlanPreview, Rollback},
            digest_json,
            error::Code,
            node_sha256,
            paths::physical_path,
            Changeset, Confirmation, ConfirmationBinding, Effect, EffectKind, Effects, FileChange,
            Instance, LocalPaths, NodeState, Ownership, Plan, Receipt, ReceiptEntry, Recovery,
            ResolvedSkill, ResolvedTarget, ScopedView, SkillInstall, TxLock,
        },
        diff::{format_of, Differ},
        drift::{left, Drift},
        effective::{
            self, exec, held,
            standing::{self, Standing},
            Ledger, RecordKind,
        },
        effects::{self as fx, EntryKey},
        layout::single::{self, Expansion},
        secrets::{
            grants,
            sealed::{Confidential, Reach},
        },
        sync::{
            between, follow_again, fresh_effects, graded, not_as_approved, noticed, standing,
            Engine, Holding,
        },
        takeover::{
            agent_name,
            legacy::{places, too_short},
            store::{load_state, TakeoverState},
            verify,
        },
        writer::{check_permissions, past, Rebuild, Side, SwitchReceipt, Writer},
    },
    Result,
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

/// The plan of the selected layout's only target, as `local.plan` shows it and `local.apply`
/// recomputes it.
struct NativePlan {
    repairing: bool,
    overwrites_edit: bool,
    preview: PlanPreview,
    binding: ConfirmationBinding,
    changes: Changeset,
    resolved: targets::Resolved,
    /// Held copies those references and copy installs need that are not on this machine yet.
    copies: Vec<FileChange>,
    /// What the person is told about links it writes behind.
    linked: Vec<String>,
    /// The effective ledger as this apply leaves it.
    record: Option<effective::Staged>,
    /// Files whose permissions this apply tightens because they hold encrypted content.
    tightened: Vec<String>,
    /// Connections that go out of a file others are in too.
    connections: Vec<String>,
    /// What stays in the agent's files although the target no longer has it.
    stays: Vec<String>,
    /// Secrets this takes back, and what to do about them.
    withdrawn: Vec<String>,
    /// Secrets released for this landing before it was to be written: this writes them.
    due: Option<grants::Due>,
}

fn writer(ctx: &Ctx) -> Writer {
    Writer::new(ctx.env.paths())
}

/// What this library ever kept encrypted: never shown, and readable by the owner only.
pub(super) fn confidential(ctx: &Ctx) -> Result<Confidential> {
    let state = active(ctx.env)?.state;
    Ok(Confidential::load(&trusted_staging(ctx.env, &state)))
}

/// `before` of a native binding: each path's current node digest plus its recorded ownership.
pub(super) fn before_digest(changes: &Changeset, owned: &Ownership) -> Result<String> {
    let state: Vec<_> = changes
        .changes
        .iter()
        .map(|c| (&c.path, node_sha256(&c.before), owned.get(&c.path)))
        .collect();
    digest_json(&state)
}

/// Every native path must pass the physical check before it is written.
pub(super) fn check_nodes(ctx: &Ctx, changes: &Changeset) -> Result<()> {
    for c in &changes.changes {
        ctx.env.check_path(&c.path)?;
        // Below a link this batch turns into a directory there is nothing yet; the link itself
        // is checked, and the writer never goes through it.
        if !changes.below_link(&c.path) {
            ctx.env.guard().verify_node(&c.path)?;
        }
        check_permissions(c).map_err(|e| super::at_home(ctx.env.home(), e))?;
    }
    Ok(())
}

/// The addressed target of the selected layout, from reviewed library bytes only and checked
/// against this machine's choices (see `targets`).
fn reviewed_target(
    ctx: &Ctx,
    params: &Value,
    damaged: &BTreeMap<String, String>,
) -> Result<Source> {
    if let Some(live) = targets::Live::load(ctx.env)? {
        // A broken landing has no approved rendering to replay. Resolve just its
        // replacement from the same verified staging commit used by sync.
        if let Some(id) = text(params, "target")
            .filter(|id| live.back.ledger.available(id).is_err() || damaged.contains_key(*id))
        {
            let own;
            let lock = match ctx.lock {
                Some(lock) => lock,
                None => {
                    own = ctx.env.lock()?;
                    &own
                }
            };
            let landed = targets::landed_at(
                ctx.env,
                lock,
                &live.active.state,
                &live.active.choice()?.selection,
                &live.back.head,
            )?;
            let resolved = landed
                .ready
                .into_iter()
                .find(|r| r.target.id == id)
                .ok_or_else(|| live.back.refusal(ctx.env))?;
            return Ok(Source {
                resolved,
                head: live.back.head,
                expansion: None,
                live: None,
                waits: Vec::new(),
            });
        }
        return held_back_target(ctx.env, live, params);
    }
    let approved = targets::Approved::load(ctx.env)?;
    let view = approved.opened(ctx.env)?;
    let expansion = approved.expansion(ctx.env, &view)?;
    if let Some(id) = text(params, "target").filter(|id| expansion.get(id).is_none()) {
        let ledger = effective_ops::ledger(ctx.env)?;
        if let Some(landing) = ledger.landings.get(id) {
            if let Some(stopped) = targets::stopped(ctx.env, &landing.instance) {
                return Err(ctx.env.adapters().refusal(&stopped));
            }
            return Err(Code::Blocked
                .err("这套配置里已没有这一份，要不要从这台电脑移除还在等你决定")
                .details(json!({
                    "items": ledger.waiting(Some(id)),
                    "next": "先运行一次同步（sync.run），再接受那个改动（sync.decide）",
                })));
        }
    }
    let id = targets::pick(&expansion, text(params, "target"))?;
    let resolved = targets::resolve(ctx.env, &view, &expansion, &id)?;
    Ok(Source {
        resolved,
        head: approved.head.clone(),
        expansion: Some(expansion),
        live: None,
        waits: Vec::new(),
    })
}

/// What `local.plan` renders and where it comes from.
struct Source {
    resolved: targets::Resolved,
    head: String,
    /// The layout this machine follows, unless C4 holds the active worktree back.
    expansion: Option<single::Expansion>,
    /// While C4 holds the active worktree back: the landing rendered as the last round rendered
    /// it, and what its connections are bound to (review B N2).
    live: Option<(ResolvedTarget, BTreeMap<String, Vec<effective::Bound>>)>,
    /// What the worktree waits for then ([`super::state::HeldBack::steps`]).
    waits: Vec<String>,
}

/// While C4 holds the active worktree back, a target is what this machine has live: its
/// effective landing. The plan then only restores what is approved; a landing the ledger does
/// not hold yet (new, or changed by a layout edit) waits for the decisions like the worktree.
fn held_back_target(env: &ServiceEnv, live: targets::Live, params: &Value) -> Result<Source> {
    let landings = &live.back.ledger.landings;
    let id = match text(params, "target") {
        Some(id) => id.to_owned(),
        None => {
            let ids: Vec<&String> = landings.keys().collect();
            match ids.as_slice() {
                [only] => (*only).clone(),
                _ => {
                    return Err(Code::InvalidParams
                        .err("这台电脑上有好几份配置，请指明是哪一个（target）")
                        .details(json!({"targets": ids})))
                }
            }
        }
    };
    let Some(landing) = landings.get(&id) else {
        return Err(live.back.refusal(env));
    };
    targets::still_there(env, &id, &landing.instance)?;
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
            unreadable: Default::default(),
            kept: BTreeMap::new(),
            first: false,
        },
        head: live.back.head.clone(),
        expansion: None,
        live: Some((shown, landing.bound.clone())),
        waits: live.back.steps(env),
    })
}

/// C4 keeps every entry of an open target that waits for a decision, or that this machine undid;
/// writing the target here would overwrite them. A target that is not open is let through:
/// `local.apply` confirms the whole of it as a layout change, with every effect it has. So is one
/// nothing was approved for under this ID, as after the layout gave its place a new one: there
/// is no version of an entry that would have to stay.
fn refuse_waiting(ctx: &Ctx, ledger: &Ledger, target: &str) -> Result<()> {
    let mut waiting = ledger.waiting(Some(target));
    // Nobody can decide about an entry that cannot be read; the plan leaves it as it is. What
    // only waits for a place the agent has something of its own at is decided by applying: the
    // plan says what of the agent's goes.
    let undecidable = (ledger.held.iter()).filter(|h| h.unreadable() || h.only_own());
    let undecidable: BTreeSet<String> = undecidable.map(|h| h.key.to_string()).collect();
    waiting.retain(|item| !undecidable.contains(item));
    let approved = ledger.landings.get(target);
    let nothing = approved.is_none_or(|l| effective::items(&l.target).is_empty())
        && ledger.pins.iter().all(|p| p.key.target != target)
        && (ledger.held.iter())
            .filter(|h| h.key.target == target)
            .all(|h| h.base.is_none());
    if waiting.is_empty() || nothing {
        return Ok(());
    }
    // One nobody can decide about before the person changed what is there says so itself.
    for held in (ledger.held.iter()).filter(|h| waiting.contains(&h.key.to_string())) {
        if let Some((path, why)) = own_places::stuck(held) {
            return Err(Code::Blocked
                .err(why)
                .details(json!({"path": path, "items": waiting})));
        }
    }
    // Only a hint: when it cannot be worked out now, deciding one by one works as well.
    let changes = effective_ops::code_changes_of(ctx, ledger, target).unwrap_or_default();
    let only_kept = ledger.held.iter().all(|h| h.key.target != target);
    let next = match changes.is_empty() {
        true if only_kept => format!(
            "这几条你在这台电脑上选过保持不变。先重新跟着更新，同步一次，再写入；同步以后又列在「待处理」里的，先接受。{}",
            follow_again(&waiting)
        ),
        true => ledger.settle(Some(target)).to_owned(),
        false => {
            "`code_changes` 里是同一处代码改动停下的，别的配置也有：带上那些 `items` 一次接受或拒绝（sync.decide）；其余的先看等着决定的改动（sync.held），逐条决定".to_owned()
        }
    };
    Err(Code::Blocked
        .err("这份配置还有改动在等你决定，什么都没写")
        .details(json!({ "items": waiting, "code_changes": changes, "next": next })))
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
/// `owned` is what is on record then.
fn recorded(
    ctx: &Ctx,
    loaded: &effective::Loaded,
    pinned: bool,
    resolved: &targets::Resolved,
    head: &str,
    bound: &BTreeMap<String, Vec<effective::Bound>>,
    m: &Materialized,
    told: impl IntoIterator<Item = Told>,
) -> Result<Option<(Ledger, effective::Staged)>> {
    let paths = ctx.env.paths();
    let replaced = &m.replaced;
    let owned = &left::after(&m.owned, &m.changes);
    let mut next = loaded.ledger.clone();
    next.told.extend(told);
    let commits = effective::items(&resolved.target)
        .keys()
        .map(|(slot, id)| {
            let kept = resolved.kept.get(&(*slot, id.clone()));
            let commit = kept.map_or(head, String::as_str);
            (effective::slot_key(*slot, id), commit.to_owned())
        })
        .collect();
    // A connection that leaves takes the record of its installed credential with it, unless the
    // credential stays behind in what a person edited.
    let host = ctx.env.adapters();
    let released = grants::Released::new(&loaded.ledger, &host, paths, Some(ctx.env));
    let read = |path: &Path| verify::read_node(ctx.env.guard(), path);
    let stays = effective::items(&resolved.target);
    for id in replaced.iter().chain([&resolved.target.id]) {
        let before = next.landings.get(id);
        for (slot, entry) in before
            .map_or_else(BTreeMap::new, |l| effective::items(&l.target))
            .into_keys()
        {
            if id != &resolved.target.id || !stays.contains_key(&(slot, entry.clone())) {
                let key = fx::EntryKey::new(id, slot, &entry).to_string();
                if !released.lingers(&key, &m.owned, &m.changes, &read) {
                    next.released.remove(&key);
                }
            }
        }
    }
    grants::follow(&mut next, &loaded.ledger, &host);
    grants::settle(&mut next, &host, paths, Some(ctx.env), &m.changes);
    // Something of a landing that leaves or moves with this may stay where it was.
    let moves = |id: &String, l: &effective::Landing| {
        replaced.contains(id) || id == &resolved.target.id && l.moved_to(&resolved.instance)
    };
    let gone: Vec<_> = (next.landings.iter())
        .filter(|(id, l)| moves(id, l))
        .map(|(_, l)| l.place())
        .collect();
    // The landings whose place this target takes are gone, with everything they waited for. So
    // is what this target waited for: with entries still waiting only a landing that is not open
    // gets here (`refuse_waiting`), and the person confirmed all of it.
    replaced.iter().for_each(|id| next.close(id));
    next.open(&resolved.target.id, &resolved.instance, &load_state(paths)?);
    next.landings.retain(|id, _| !replaced.contains(id));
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
    next.rebuilding(&resolved.target.id);
    if !pinned {
        next.checkout = Some(head.to_owned());
    }
    left::keep(&mut next, gone, owned, &host);
    if next == loaded.ledger {
        return Ok(None);
    }
    let staged = next.stage(paths, &loaded.node, &m.confidential)?;
    Ok(Some((next, staged)))
}

/// Entries that are never read from the worktree are served from verified local copies (C4
/// `held`): skills installed as copies, encrypted on-demand notes, whose text exists on disk only
/// there, and older versions that stay. Points `target` at them and returns the copies still to write.
fn serve_copies(
    ctx: &Ctx,
    resolved: &mut targets::Resolved,
    head: &str,
    pinned: bool,
) -> Result<Vec<FileChange>> {
    let targets::Resolved { target, kept, .. } = resolved;
    let paths = ctx.env.paths();
    let root = held::root(paths);
    let state = active(ctx.env)?.state;
    let staging = trusted_staging(ctx.env, &state);
    let mut changes = Vec::new();
    for skill in &mut target.skills {
        let older = kept.get(&(fx::Slot::Skill, skill.id.clone()));
        if pinned || skill.install == SkillInstall::Copy || older.is_some() {
            let commit = older.map_or(head, String::as_str);
            let copy = held::skill(paths, &staging, commit, skill)?;
            skill.source = copy.path;
            changes.extend(copy.changes);
        }
    }
    for note in &mut target.on_demand {
        let older = kept.get(&(fx::Slot::OnDemand, note.id.clone()));
        if pinned || note.path.starts_with(&root) || older.is_some() {
            let commit = older.map_or(head, String::as_str);
            let copy = held::note(paths, &staging, commit, note)?;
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
    resolved: &targets::Resolved,
    head: &str,
) -> Result<(
    ResolvedTarget,
    BTreeMap<String, Vec<effective::Bound>>,
    Vec<FileChange>,
)> {
    let target = &resolved.target;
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
                let key = (fx::Slot::Skill, id.clone());
                if let Some(skill) = resolved.unreadable.get(&key) {
                    return Code::Blocked
                        .err(format!("连接「{}」要用的{}", m.id, skill.words(&id)))
                        .details(json!({"mcp": m.id, "skill": id}));
                }
                Code::Blocked
                    .err("有个连接要用的技能没有装给这份配置，什么都没写")
                    .details(json!({"mcp": m.id, "skill": id}))
            })?;
            list.push(effective::Bound {
                skill: skill.clone(),
                commit: (resolved.kept.get(&(fx::Slot::Skill, id.clone())).cloned())
                    .unwrap_or(head.to_owned()),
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
pub(super) fn exclude_unmanaged(
    ctx: &Ctx,
    resolved: &targets::Resolved,
    plan: &mut Plan,
    skills: &mut [ResolvedSkill],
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
    let host = ctx.env.adapters();
    let writer = writer(ctx);
    let staging = trusted_staging(ctx.env, &state);
    let pairs = [(resolved.instance.clone(), resolved.target.clone())];
    let drift = Drift {
        host: &host,
        writer: &writer,
        staging: &staging,
        targets: &pairs,
        lock,
        records: None,
    };
    drift.exclude_unmanaged(plan, skills)
}

/// Every file the plan would write must still be readable by the next plan (the same limit as
/// every read view), or a second apply could never prove it has nothing to do.
fn check_readable(changes: &Changeset) -> Result<()> {
    for c in &changes.changes {
        if let Some(NodeState::File { content, .. }) = &c.after {
            if content.len() as u64 > ScopedView::DEFAULT_LIMIT {
                return Err(Code::TooLarge
                    .err("写出来的文件太大，写完就读不回来核对，所以什么都没写")
                    .details(json!({"limit": ScopedView::DEFAULT_LIMIT, "size": content.len()})));
            }
        }
    }
    Ok(())
}

/// A note whose text is still in the file outside the managed block is read twice by the
/// agent until takeover (C5) replaces the original with the block. Only text outside the block
/// counts: the markers and the block's own copy never do, nor does a key that is Continuo's as a
/// whole (the instructions of a Codex profile).
/// So is one whose text was edited in the library since: the agent then reads both versions.
fn duplicate_steps(
    ctx: &Ctx,
    target: &ResolvedTarget,
    head: &str,
    changes: &Changeset,
) -> Result<Vec<String>> {
    let staging = trusted_staging(ctx.env, &active(ctx.env)?.state);
    use transforms::marked::{splice, END, START};
    let mut steps = Vec::new();
    for c in &changes.changes {
        let Some(NodeState::File { content, .. }) = &c.after else {
            continue;
        };
        let Ok(text) = std::str::from_utf8(content) else {
            continue;
        };
        let keys = c.fragments.iter().filter(|f| f.sha256.is_some());
        let mut keys = keys
            .filter_map(|f| f.locator.as_deref().filter(|at| at.starts_with('/')))
            .peekable();
        let outside = match format_of(&c.path) {
            Some(format) if keys.peek().is_some() => keys.try_fold(text.to_owned(), |text, key| {
                let rest = transforms::structured::apply(format, Some(&text), key, None);
                rest.map(Option::unwrap_or_default)
            }),
            _ => splice(Some(text), START, END, None),
        };
        let Ok(outside) = outside else {
            continue;
        };
        for note in &target.always {
            let body = note.body.trim();
            // What a takeover does not take away: it only removes whole lines, and not what the
            // person may have written themselves.
            let after = |copies: usize, short: bool| match (copies, short) {
                (0, _) => "交接时也不会删它。它和别的字写在同一行，不要的话请自己删",
                (_, true) => "它太短，分不清是不是你自己写的，交接时也不会删。不要的话请自己删",
                _ => "交接后只留一份",
            };
            if !body.is_empty() && outside.contains(body) {
                steps.push(format!(
                    "原文仍在，交接前会出现重复。{} 里还有「{}」的原文，在 Continuo 管的那一段外面，agent 会读到两遍；{}",
                    c.path.display(),
                    note.id,
                    after(places(&outside, body).len(), false)
                ));
                continue;
            }
            if outside.trim().is_empty() {
                continue;
            }
            let past = staging.past_notes(head, &note.id)?;
            let mut past: Vec<_> = past
                .iter()
                .map(|old| (too_short(old), places(&outside, old).len(), old.trim()))
                .filter(|(short, copies, old)| {
                    *copies > 0 || !(*short || old.is_empty()) && outside.contains(old)
                })
                .collect();
            past.sort_by_key(|(short, copies, _)| (*short, *copies == 0));
            if let Some((short, copies, _)) = past.first() {
                steps.push(format!(
                    "原文仍在，交接前会出现重复。{} 里还有「{}」以前的原文，在 Continuo 管的那一段外面，agent 会同时读到新旧两份；{}",
                    c.path.display(),
                    note.id,
                    after(*copies, *short)
                ));
            }
        }
    }
    Ok(steps)
}

pub(super) fn retired_steps(retired: &Retired) -> Vec<String> {
    let edited = retired.edited.iter().map(|(path, locator)| {
        let at = match locator {
            Some(at) => format!("{} 里的「{at}」", path.display()),
            None => path.display().to_string(),
        };
        format!(
            "{at} 已不再给这份配置用，但被手改过，这次不动。要移除就选「恢复成知识库的样子」，要自己留着就选「不再管理这一处」（命令行是 local.reclaim 的 restore 和 unmanage）"
        )
    });
    let folders = retired.folders.iter().map(|path| {
        format!(
            "{} 里还有不是 Continuo 写的文件，目录会留下",
            path.display()
        )
    });
    edited.chain(folders).chain(retired.stays()).collect()
}

/// The native side of one render: the adapter's plan, what it changes over the current bytes,
/// and who owns those bytes.
struct Materialized {
    overwrites_edit: bool,
    plan: Plan,
    /// What the adapter itself reported, before copies were expanded into their files.
    reported: Effects,
    changes: Changeset,
    owned: Ownership,
    /// Files whose permissions this tightens because they hold encrypted content.
    tightened: Vec<String>,
    /// What the target rendered before and no longer does.
    retired: Retired,
    /// Landings the layout no longer has whose place this target takes.
    replaced: BTreeSet<String>,
    /// What this installs anew or in another way at a place other landings read too.
    installs: Vec<Shared>,
    /// Secrets that have to be released again: a landing reads them now that did not before.
    kept: grants::Kept,
    /// Who reads what once this is written.
    readers: grants::Readers,
    /// What of the agent's own goes for this.
    claimed: Vec<Own>,
    /// And what stays, so this does not write there.
    left_out: Vec<Own>,
    confidential: Confidential,
}

/// A shared block cannot be reclaimed while any reader is unavailable.
/// Point to that reader instead of sending the owner from apply to reclaim and back.
fn missing_reader<'a>(ledger: &'a Ledger, owned: &Ownership, e: &crate::Error) -> Option<&'a str> {
    let details = e.details.as_ref()?;
    if !Code::ExternalChange.is(e) || details["locator"] != transforms::marked::START {
        return None;
    }
    let fragments = owned.get(Path::new(details["path"].as_str()?))?;
    let block = fragments
        .iter()
        .find(|f| f.locator.as_deref() == Some(transforms::marked::START) && f.readers.len() > 1)?;
    ledger
        .unavailable()
        .find(|(id, _)| block.readers.contains(id))
        .map(|(id, _)| id.as_str())
}

/// Render `shown` (sources served, `${skill_dir:}` expanded) for `resolved` and hold it against
/// this machine's files. `copies` are held copies it reads that are not written yet, and
/// `expansion` the layout it belongs to (`None` for what is approved). `clears` also takes away
/// what this landing left where it was before, and takes the places where the agent has
/// something of its own; without it those are left out, as a round does. Writes nothing.
fn materialize(
    ctx: &Ctx,
    resolved: &targets::Resolved,
    shown: &ResolvedTarget,
    copies: &[FileChange],
    ledger: &Ledger,
    expansion: Option<&Expansion>,
    clears: bool,
    repairing: bool,
    confidential: Confidential,
) -> Result<Materialized> {
    let env = ctx.env;
    // B3: the host filters target options and swaps secret references for handles before the
    // adapter sees anything, and refuses operations outside the declared write scope.
    let rendered = env.adapters().render(&resolved.instance, shown)?;
    let mut plan = rendered.plan;
    // Everything the target renders, also what this machine keeps out of its hands.
    let rendered_plan = plan.clone();
    let reported = plan.effects.clone();
    let mut skills = shown.skills.clone();
    exclude_unmanaged(ctx, resolved, &mut plan, &mut skills)?;
    let target = &resolved.target;
    if plan.blocked() {
        if let Some(stopped) = env.adapters().stopped(&resolved.instance) {
            return Err(env.adapters().refusal(&stopped));
        }
        let items: Vec<_> = plan
            .degradations
            .iter()
            .filter(|d| d.support == crate::v2::contract::Support::Blocked)
            .map(|d| serde_json::json!({"item": d.item, "reason": d.reason}))
            .collect();
        return Err(Code::Blocked
            .err("有内容这个 agent 用不了，什么都没写")
            .details(serde_json::json!({"blocked": items})));
    }
    let scope = rendered.scope;
    for s in &scope.write {
        check_scope(env, s)?;
    }
    let view = HostView::open(&scope.write, &scope.fields)?;
    let mut owned = writer(ctx).ownership()?;
    // What this landing left before and is gone since is no edit of anything, and what is there
    // as it left it is its own.
    let host = env.adapters();
    let mut mine = Users::default();
    mine.add(&target.id, Some(&rendered_plan), &shown.skills);
    let forgotten = left::forget(
        ledger,
        &mut owned,
        &host,
        Some(&target.id),
        |place| targets::judged(env, place),
        |id, (path, locator)| mine.renders(id, path, locator),
    );
    let Applying { users, replaced } = leaving::applying(
        ctx,
        ledger,
        expansion,
        &owned,
        &target.id,
        &rendered_plan,
        &shown.skills,
    )?;
    let receipts = writer(ctx).receipts()?;
    let (id, instance) = (&target.id, &resolved.instance);
    left::recall(
        &mut owned,
        &receipts,
        &host,
        id,
        instance,
        |path, locator| users.renders(id, path, locator),
    );
    let (mut claimed, mut left_out) = (Vec::new(), Vec::new());
    let returned = own::returned(&receipts);
    let own = own::find(
        &instance.agent,
        &plan.ops,
        &skills,
        &owned,
        &returned,
        |_| false,
        &view.materializer(),
    )?;
    for own in own {
        if clears {
            own::claim(&mut owned, &own, &view.materializer())?;
            claimed.push(own);
        } else {
            own::without(
                &mut plan.ops,
                &own.place,
                &planner::PhysicalPaths::from_fs(),
            )?;
            left_out.push(own);
        }
    }
    planner::expand_copies(
        &mut plan,
        &skills,
        &scope.write,
        Some(&held::sources(&skills, copies)?),
    )?;
    let mut changes = transforms::changeset(&plan, &scope.write, view.materializer())?;
    let blocking = swap::complete(&mut changes, &view.materializer(), &owned)?;
    if !blocking.is_empty() {
        return Err(Code::ExternalChange
            .err("要换成链接的目录里，有不是 Continuo 写的文件，或者写完又被改过，所以什么都没写")
            .details(json!({ "paths": blocking })));
    }
    check_nodes(ctx, &changes)?;
    check_readable(&changes)?;
    // A managed region edited by hand, removed by hand, or present without a record on this
    // machine is never overwritten.
    let guard = env.guard();
    let read = |path: &Path| verify::read_node(guard, path);
    // Rebuilding takes explicit owner approval of the current bytes. Only
    // fragments solely owned by this landing can be reclaimed this way.
    let mut checked = std::borrow::Cow::Borrowed(&owned);
    let mut overwrites_edit = false;
    if repairing {
        for op in &plan.ops {
            let path = op.op.path();
            let Some(change) = changes.changes.iter().find(|c| c.path == path) else {
                continue;
            };
            let fragments = checked.to_mut().get_mut(path).into_iter().flatten();
            for f in fragments.filter(|f| {
                f.locator == op.op.locator()
                    && f.sha256.is_some()
                    && f.readers == [target.id.as_str()]
            }) {
                let now = transforms::fragment_sha256(&op.op, change.before.as_ref())?;
                overwrites_edit |= !change.is_noop() && now.is_some() && f.sha256 != now;
                f.sha256 = now;
            }
        }
    }
    transforms::check_owned(&plan, &changes, &checked).map_err(|mut e| {
        if let Some(id) = missing_reader(ledger, &owned, &e) {
            let hint =
                format!("请先另存手改内容，手动把共用段落改回上次写入的原文，再重新写入配置 {id}");
            e.message = format!("这段文字由多份配置共用，配置 {id} 的记录读不了。{hint}");
            if let Some(details) = &mut e.details {
                details["reason"] = json!("shared_record_missing");
                details["next"] = json!(hint);
            }
        }
        let e = ledger.renamed(&host, &owned, [(&target.id, &resolved.instance)], e);
        grants::Released::new(ledger, &host, env.paths(), Some(env)).edited(&owned, &read, e)
    })?;
    own::clear(&mut changes, &claimed, &view.materializer())?;
    let installs = installs::shared(&target.id, &plan, &changes, &users);
    keep_readers(&mut changes, &owned, &replaced);
    let keep = keeping(env, ledger, &owned, &host, &read, |there| {
        there.retain(|id, _| !replaced.contains(*id));
        there.insert(&target.id, &resolved.instance);
    });
    let mut kept = keep.run(&[&plan], &mut changes, &|_| false)?;
    // What this target rendered before and no longer does goes with the same confirmation,
    // unless another landing still uses it or the person edited it. So does what the landings
    // it replaces had, and what it had at another root.
    let mut retired = {
        let (mut write, mut fields) = (scope.write.clone(), scope.fields.clone());
        for id in replaced.iter().chain([&target.id]) {
            let Some(old) = ledger.landings.get(id) else {
                continue;
            };
            if old.moved_to(&resolved.instance) {
                let old = leaving::openable(env, env.adapters().scope(&old.instance)?);
                write.extend(old.write);
                fields.extend(old.fields);
            }
        }
        let view = HostView::open(&write, &fields)?;
        retire(
            &mut changes,
            &owned,
            &users,
            view.materializer(),
            &write,
            &fields,
            env.home(),
            |reader, path, f| {
                replaced.contains(reader)
                    || reader == target.id && users.dropped(reader, path, &f.locator)
            },
        )?
    };
    if clears {
        for place in leaving::take(env, ledger, &owned, &users, &target.id, &mut changes) {
            retired.extend(place.retired);
        }
    }
    keep.settle(&mut changes, &mut kept, &retired.by_hand)?;
    kept.all_written()?;
    forgotten.record(&mut changes, &owned);
    check_nodes(ctx, &changes)?;
    let tightened = confidential.tighten(&mut changes, &owned, Reach::All);
    changes.links = host.links([&resolved.instance], &changes)?;
    let readers = keep.readers;
    Ok(Materialized {
        overwrites_edit,
        plan,
        reported,
        changes,
        owned,
        tightened,
        retired,
        replaced,
        installs,
        kept,
        readers,
        claimed,
        left_out,
        confidential,
    })
}

/// What a change does to the secrets that are released: `then` makes the landings on this
/// machine what they are after it.
fn keeping<'a>(
    env: &'a super::ServiceEnv,
    live: &'a Ledger,
    owned: &'a Ownership,
    host: &'a AdapterHost,
    read: &'a dyn Fn(&Path) -> Result<Option<NodeState>>,
    then: impl FnOnce(&mut BTreeMap<&'a String, &'a Instance>),
) -> grants::Keep<'a> {
    let mut there = live
        .landings
        .iter()
        .map(|(id, l)| (id, &l.instance))
        .collect();
    then(&mut there);
    grants::Keep {
        released: grants::Released::new(live, host, env.paths(), Some(env)),
        owned,
        readers: grants::Readers::new(host, there),
        pins: live.pins.iter().map(|p| p.key.clone()).collect(),
        read,
    }
}

/// Several landings may read one region (every Codex profile reads the shared `AGENTS.md`), and
/// this plan is for one of them: the others stay on record. Without them the next round, which
/// renders all of them together, would take them for new readers. The landings in `gone` leave
/// with this plan.
fn keep_readers(changes: &mut Changeset, owned: &Ownership, gone: &BTreeSet<String>) {
    for c in &mut changes.changes {
        let recorded = owned.get(&c.path).map(Vec::as_slice).unwrap_or(&[]);
        for f in c.fragments.iter_mut().filter(|f| f.sha256.is_some()) {
            let Some(previous) = recorded
                .iter()
                .find(|p| p.locator == f.locator && p.sha256.is_some())
            else {
                continue;
            };
            let stay = |r: &&String| !gone.contains(*r);
            if f.readers.iter().all(|r| previous.readers.contains(r)) {
                f.readers = previous.readers.iter().filter(stay).cloned().collect();
            } else {
                f.readers
                    .extend(previous.readers.iter().filter(stay).cloned());
                f.readers.sort();
                f.readers.dedup();
            }
        }
    }
}

/// What a library edit does to one landing ([`impact`]).
pub(super) struct Impact {
    pub files: Vec<FileSummary>,
    pub effects: BTreeMap<EntryKey, Effects>,
    pub along: BTreeMap<EntryKey, Effects>,
}

/// Native files one landing would change if this machine rendered `shown` now, for the impact
/// of a library edit: the same render, scope, hand-edit, removal and size checks as
/// `local.plan`. Also what that native diff adds to the effects of the `moving` entries, judged
/// as a round does against the `approved` landing, and who else reads them: that is said where
/// something asks, and asks nothing itself.
pub(super) fn impact(
    ctx: &Ctx,
    resolved: &targets::Resolved,
    shown: &ResolvedTarget,
    copies: &[FileChange],
    ledger: &Ledger,
    expansion: Option<&Expansion>,
    confidential: Confidential,
    approved: Option<&(Instance, ResolvedTarget)>,
    moving: &BTreeSet<EntryKey>,
) -> Result<Impact> {
    let m = materialize(
        ctx,
        resolved,
        shown,
        copies,
        ledger,
        expansion,
        false,
        false,
        confidential,
    )?;
    let before = approved.into_iter().flat_map(|(i, t)| reported(ctx, i, t));
    let adapter = BTreeMap::from([(shown.id.clone(), fresh_effects(&m.reported, before))]);
    let served = shown.skills.iter().map(|s| s.source.clone()).collect();
    let mut effects = Engine::derived(&m.changes, &m.owned, &adapter, &served, moving);
    for s in standing(&m.changes, &m.owned) {
        for key in moving.iter().filter(|k| s.has(k)) {
            let effects = effects.entry(key.clone()).or_default();
            effects.extend(s.shown(&m.confidential));
        }
    }
    let mut along: BTreeMap<EntryKey, Effects> = BTreeMap::new();
    // Also a link that stays as it is: what is behind it may move.
    if !m.changes.changes.is_empty() {
        let found = beside(ctx, resolved, ledger, expansion, &m.owned)?;
        let agent = |_: &str| Some(resolved.instance.agent.clone());
        let library = physical_path(&active(ctx.env)?.state.repo);
        let folder = |_: &EntryKey| Ahead::Edited;
        let folder: (&Path, &dyn Fn(&EntryKey) -> Ahead) = (&library, &folder);
        for (k, list) in noticed(&m.changes, &m.owned, moving, &agent, &found, folder) {
            let (new, known): (Vec<_>, Vec<_>) =
                list.into_iter().partition(|n| n.asks(&ledger.told));
            let said = known.into_iter().map(|n| n.effect).collect();
            along.insert(k.clone(), Effects(said));
            let of = effects.entry(k).or_default();
            of.0.extend(new.into_iter().map(|n| n.effect));
        }
    }
    for e in effects.values_mut().chain(along.values_mut()) {
        m.confidential.screen(e);
    }
    let mut files = Differ::new(ctx.env.home(), m.confidential).files(&m.changes, &m.owned);
    files.retain(|f| f.change != Change::Unchanged);
    Ok(Impact {
        files,
        effects,
        along,
    })
}

/// What the adapter reports of a landing as it is approved; nothing when it cannot be rendered.
fn reported(ctx: &Ctx, instance: &Instance, target: &ResolvedTarget) -> Vec<Effect> {
    let rendered = ctx.env.adapters().render(instance, target);
    rendered.map_or_else(|_| Vec::new(), |r| r.plan.effects.0)
}

/// Effects of applying one landing (§12.16): the entries it did not have, or had at another
/// version, and what its files hold that this machine's do not yet. What is there already was
/// confirmed when it was written: a plan whose files are all unchanged asks nothing.
fn arriving(
    ctx: &Ctx,
    ledger: &Ledger,
    next: Option<&Ledger>,
    target: &str,
    m: &Materialized,
) -> Result<Effects> {
    let approved = ledger.rendered(ctx.env.paths()).unwrap_or_default();
    let before = approved
        .iter()
        .filter(|(_, t)| t.id == target)
        .flat_map(|(i, t)| reported(ctx, i, t));
    let moving = transforms::moving_effects(&m.reported, &m.changes, &m.owned);
    let mut rest = Effects(fresh_effects(&moving, before));
    rest.extend(transforms::derive_effects(&m.changes, &m.owned));
    rest.extend(transforms::fragment_effects(&m.changes, &m.owned));
    let entries = entries(ctx, ledger, next.unwrap_or(ledger))?;
    graded(&m.changes, &m.owned, entries, rest, &m.confidential)
}

/// Other agents that read what `m` writes. Without [`Told`] it is only said where something asks
/// anyway: Continuo writes them as well, or the person was told already.
fn looking(
    ctx: &Ctx,
    resolved: &targets::Resolved,
    ledger: &Ledger,
    expansion: Option<&Expansion>,
    m: &Materialized,
) -> Result<Vec<(Effect, Option<Told>)>> {
    let (mut out, mut known) = (Vec::new(), BTreeSet::new());
    let written: Vec<_> = m.changes.changes.iter().filter(|c| alters(c)).collect();
    if written.is_empty() {
        return Ok(out);
    }
    let found = beside(ctx, resolved, ledger, expansion, &m.owned)?;
    let writers = BTreeSet::from([resolved.instance.agent.as_str()]);
    for c in written {
        for o in &found {
            let Some(seen) = o.meets(&c.path, &writers) else {
                continue;
            };
            let effect = effect(&c.path, &agent_name(&o.agent), &seen, None);
            let told = o.told(seen);
            if known.insert(told.clone()) {
                let asks = !o.written && !ledger.told.contains(&told);
                out.push((effect, asks.then_some(told)));
            }
        }
    }
    Ok(out)
}

/// The agents that look on while the landing `resolved` is written.
fn beside(
    ctx: &Ctx,
    resolved: &targets::Resolved,
    ledger: &Ledger,
    expansion: Option<&Expansion>,
    owned: &Ownership,
) -> Result<Vec<Onlooker>> {
    let takeover = load_state(ctx.env.paths())?;
    let mut listed = expansion.map(onlookers::listed).unwrap_or_default();
    listed.insert(resolved.target.id.clone(), resolved.instance.clone());
    let open = |id: &str| {
        let at = ledger.landings.get(id).map(|l| &l.instance);
        at.is_some_and(|at| {
            Standing::of(ledger, &takeover, id, at) == Standing::Open
                && targets::stopped(ctx.env, at).is_none()
        })
    };
    let written = |id: &str| id == resolved.target.id || open(id);
    onlookers::onlookers(ctx.env, onlookers::places(&listed, ledger, written), owned)
}

/// Effects of the entries that arrive when the ledger goes from `now` to `then`.
fn entries(ctx: &Ctx, now: &Ledger, then: &Ledger) -> Result<Effects> {
    if now.landings == then.landings {
        return Ok(Effects::none());
    }
    let state = active(ctx.env)?.state;
    let staging = trusted_staging(ctx.env, &state);
    between(
        &staging,
        &state.repo,
        ctx.env.home(),
        ctx.env.paths(),
        now,
        then,
    )
}

fn native_plan(ctx: &Ctx, params: &Value) -> Result<NativePlan> {
    let env = ctx.env;
    let writer = writer(ctx);
    let receipts = writer.current_receipts(None, None)?;
    let damaged = writer.damaged_baselines(&receipts, env.guard(), None);
    let source =
        reviewed_target(ctx, params, &damaged).map_err(|e| effective_ops::named(ctx, e))?;
    let (mut resolved, head) = (source.resolved, source.head);
    let loaded = Ledger::load_among(env.paths(), &writer, &receipts)?;
    let ledger = &loaded.ledger;
    let repairing =
        ledger.available(&resolved.target.id).is_err() || damaged.contains_key(&resolved.target.id);
    let pinned = source.expansion.is_none();
    let held_back = source.live.is_some();
    // Applying is how the person has a landing they gave back written again. What the ledger
    // records of it is from before the takeover, so it is not applied while the worktree waits.
    let standing = Standing::of(
        ledger,
        &load_state(env.paths())?,
        &resolved.target.id,
        &resolved.instance,
    );
    let given_back = standing == Standing::GivenBack;
    if matches!(standing, Standing::Lost | Standing::Abandoned) {
        standing.check(&resolved.target.id)?;
    }
    // Where an earlier tool writes again nothing is written by itself; the person may.
    let open = matches!(standing, Standing::Open | Standing::WrittenBack);
    let started = ledger.started(&resolved.target.id, &resolved.instance);
    resolved.keep(ledger, given_back);
    if held_back && !open {
        let waiting = targets::Live::load(env)?.map(|live| live.back.refusal(env));
        return Err(waiting.unwrap_or_else(|| Code::PlanChanged.err("情况变了，请重新预览")));
    }
    // Before anything about entries that wait: they wait for the agent then, not for a decision.
    // A held-back landing has the version on record, not the one the agent has now.
    if let Some(stopped) = targets::stopped(env, &resolved.instance) {
        return Err(env.adapters().refusal(&stopped));
    }
    // A held-back landing keeps waiting entries at their approved versions, as C4 does; only a
    // render from `main` would overwrite them.
    if !held_back && open && !repairing {
        refuse_waiting(ctx, ledger, &resolved.target.id)?;
    }
    if let Some(why) = resolved.incomplete() {
        let target = &resolved.target.id;
        return Err(Code::Blocked.err(why).details(json!({ "target": target })));
    }
    let (shown, bound, copies) = match source.live {
        Some((shown, bound)) => (shown, bound, Vec::new()),
        None => {
            let mut copies = serve_copies(ctx, &mut resolved, &head, pinned)?;
            let (shown, bound, more) = bind_skill_dirs(ctx, &resolved, &head)?;
            // The same version may be installed as a copy and run by a connection.
            copies.extend(more);
            let mut seen = BTreeSet::new();
            copies.retain(|c| seen.insert(c.path.clone()));
            (shown, bound, copies)
        }
    };
    let m = materialize(
        ctx,
        &resolved,
        &shown,
        &copies,
        ledger,
        source.expansion.as_ref(),
        !held_back,
        repairing,
        confidential(ctx)?,
    )?;
    // Held back: the landing is the ledger's own, and the checkout stays where the round left it.
    let looking = looking(ctx, &resolved, ledger, source.expansion.as_ref(), &m)?;
    let (next, record) = match held_back {
        true => (None, None),
        false => {
            let told = looking.iter().filter_map(|(_, told)| told.clone());
            recorded(ctx, &loaded, pinned, &resolved, &head, &bound, &m, told)?.unzip()
        }
    };
    let mut effects = arriving(ctx, ledger, next.as_ref(), &resolved.target.id, &m)?;
    let (new, along): (Vec<_>, Vec<_>) = looking.into_iter().partition(|(_, told)| told.is_some());
    effects.0.extend(new.into_iter().map(|(effect, _)| effect));
    let Materialized {
        overwrites_edit,
        plan,
        changes,
        owned,
        tightened,
        retired,
        replaced,
        installs,
        mut kept,
        readers,
        claimed,
        left_out,
        confidential,
        ..
    } = m;
    let mut due = match standing {
        Standing::Open | Standing::WrittenBack => None,
        _ => handlers::due(env, &BTreeSet::from([resolved.target.id.clone()]))?,
    };
    if let Some(due) = &mut due {
        due.settle(&[&plan], &readers)?;
        kept.refilled(&due.places());
        due.effects(&mut effects);
    }
    let mut withdrawn = kept.steps();
    withdrawn.extend(due.iter().flat_map(grants::Due::steps));
    let target = resolved.target.clone();
    let host = env.adapters();
    let its = |(c, _): &(&FileChange, _)| !read_by(c, &owned).is_empty();
    if let Some((_, o)) = host.unwritable(&changes).into_iter().find(its) {
        return Err(host.barred(&target.id, &target.agent, &o));
    }
    installs::check(
        ctx,
        &target.id,
        &installs,
        ledger,
        source.expansion.as_ref(),
    )?;
    beside::check(ctx, ledger, &resolved, &plan, &changes, &owned, &replaced)?;
    if repairing {
        effects.push(
            EffectKind::Takeover,
            Some(target.home.display().to_string()),
            format!(
                "配置 {} 的记录损坏或丢失，先备份现有文件，再按库里当前的内容重新写入",
                target.id
            ),
        );
    }
    if started && !approved_landing(ledger, &resolved)? {
        effects.push(
            EffectKind::LayoutChange,
            Some(target.home.display().to_string()),
            format!(
                "配置 {} 在这台电脑上是新的，或者换了目录、agent 或选项",
                target.id
            ),
        );
    }
    if given_back {
        effects.push(
            EffectKind::LayoutChange,
            Some(target.home.display().to_string()),
            format!(
                "配置 {} 已还原到交接前。这次写入成功后，它会恢复自动更新",
                target.id
            ),
        );
    } else if !started {
        effects.push(
            EffectKind::LayoutChange,
            Some(target.home.display().to_string()),
            format!(
                "第一次写入配置 {}。写入成功后，库里的文字改动会自动写进去",
                target.id
            ),
        );
    }
    for (path, tool, stop) in takeover_ops::written_back(ctx, &target.id)? {
        effects.push(
            EffectKind::LayoutChange,
            Some(path.display().to_string()),
            format!("旧工具（{tool}）又写了这里，会和 Continuo 来回覆盖。先停掉它：{stop}。它写的内容还在时，这份配置只在你点「写进去」时才写"),
        );
    }
    for own in &claimed {
        if let Some(goes) = own.goes() {
            let path = own.place.0.to_str().map(str::to_owned);
            effects.push(EffectKind::Takeover, path, goes);
        }
    }
    if !effects.0.is_empty() {
        let along = along.into_iter().map(|(effect, _)| effect);
        effects.0.extend(along);
    }
    let mut manual_steps = plan.manual_steps;
    manual_steps.extend(left_out.iter().map(Own::words));
    manual_steps.extend(resolved.left_out());
    let linked = changes.linked(env.home());
    manual_steps.extend(linked.iter().cloned());
    manual_steps.extend(tightened.iter().cloned());
    manual_steps.extend(withdrawn.iter().cloned());
    manual_steps.extend(duplicate_steps(ctx, &target, &head, &changes)?);
    manual_steps.extend(retired_steps(&retired));
    manual_steps.extend(source.waits);
    let mut scope: Vec<String> = vec![target.id.clone()];
    if repairing {
        scope.push(format!(
            "reapply:{head}:{}",
            digest_json(&node_sha256(&loaded.node))?
        ));
    }
    scope.extend(replaced.iter().map(|id| format!("replaces:{id}")));
    manual_steps.extend(replaced.iter().map(|id| {
        format!(
            "这套配置里已没有 {id}，它的文件由 {} 接手，多出来的一并移除",
            target.id
        )
    }));
    let binding = ConfirmationBinding::new(
        "local.apply",
        scope,
        before_digest(&changes, &owned)?,
        target.digest()?,
        // The files may stay the same while the code a connection loads does not.
        match &due {
            Some(due) => digest_json(&(changes.digest()?, &effects, due.digest()?))?,
            None => digest_json(&(changes.digest()?, &effects))?,
        },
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
        kept_packages: retired.kept.clone(),
        files: Differ::new(env.home(), confidential).files(&changes, &owned),
    };
    Ok(NativePlan {
        repairing,
        overwrites_edit,
        linked,
        tightened,
        connections: retired.connections(),
        stays: retired.stays(),
        withdrawn,
        due,
        preview,
        binding,
        changes,
        resolved,
        copies,
        record,
    })
}

pub(super) fn plan(ctx: &Ctx, params: &Value) -> Result<Value> {
    if let Some(left) = leaving::departed(ctx, params)? {
        return Ok(serde_json::to_value(left.preview)?);
    }
    let planned = native_plan(ctx, params)?;
    let mut preview = planned.preview;
    let ledger = effective_ops::ledger(ctx.env)?;
    if !ledger.nothing_released() {
        let releases = Releases::load(ctx.env, &ledger)?;
        let target = &planned.resolved.target.id;
        let steps = releases.steps(&ledger, target);
        for (entry, words) in steps.union(&releases.behind(target)) {
            // What this takes back itself says what comes after it.
            let said = format!("连接「{entry}」");
            if !planned.withdrawn.iter().any(|step| step.contains(&said)) {
                preview.manual_steps.push((*words).to_owned());
            }
        }
    }
    Ok(serde_json::to_value(preview)?)
}

struct WritePlan {
    rebuild: Option<Rebuild>,
    changes: Changeset,
    texts: effective::texts::Pending,
    files: Vec<FileSummary>,
    /// Files a rollback leaves to the landings that came to read them since.
    kept: Vec<Kept>,
    /// Skills a rollback leaves as a whole although nothing uses them any more.
    packages: Vec<KeptPackage>,
    /// What else stays, and what does not come back.
    manual_steps: Vec<String>,
    reverts: Option<String>,
    due: Option<grants::Due>,
    /// Whose apply a rollback takes back.
    of: BTreeSet<String>,
}

fn summary_lines(first: &str, files: &[FileSummary]) -> Vec<String> {
    let mut lines: Vec<String> = files
        .iter()
        .filter_map(|f| {
            let verb = match f.change {
                Change::Create => "新建",
                Change::Modify => "修改",
                Change::Remove => "删除",
                Change::Unchanged => return None,
            };
            Some(format!("{verb} {}", f.path.display()))
        })
        .collect();
    let first = match lines.len() {
        0 => format!("{first}，不改任何文件"),
        n => format!("{first}，共 {n} 个文件"),
    };
    lines.insert(0, first);
    lines
}

/// The plan is the one the caller was shown, if it says which.
fn check_shown(params: &Value, preview: &PlanPreview) -> Result<()> {
    if text(params, "plan").is_some_and(|p| p != preview.binding) {
        return Err(Code::PlanChanged.err("预览以后情况又变了，请重新预览"));
    }
    Ok(())
}

pub(super) fn apply_prepare(ctx: &Ctx, params: &Value) -> Result<Prepared> {
    if let Some(left) = leaving::departed(ctx, params)? {
        check_shown(params, &left.preview)?;
        let target = left.preview.targets.join("、");
        let mut summary = if text(params, "action") == Some("abandon") {
            Vec::new()
        } else {
            summary_lines(
                &format!("移除配置 {target} 离开以后留在这台电脑上的内容"),
                &left.preview.files,
            )
        };
        summary.extend(left.connections);
        summary.extend(left.stays);
        let mut changes = left.changes;
        let mut texts = effective::texts::Pending::default();
        if let Some(staged) = left.ledger {
            changes.changes.push(staged.change);
            texts.extend(staged.texts);
        }
        return Ok(Prepared {
            binding: left.binding,
            effects: left.preview.effects,
            summary,
            details: Vec::new(),
            state: Box::new(WritePlan {
                rebuild: None,
                changes,
                texts,
                files: left.preview.files,
                kept: Vec::new(),
                packages: Vec::new(),
                manual_steps: Vec::new(),
                reverts: None,
                due: None,
                of: BTreeSet::new(),
            }),
        });
    }
    let planned = native_plan(ctx, params).map_err(|e| {
        // A skills directory that became another one since the person confirmed.
        match targets::unplaced(&e).filter(|_| ctx.confirmed.is_some()) {
            Some(_) => Code::PlanChanged
                .err("确认以后技能目录又变了，什么都没写")
                .details(e.details.unwrap_or_default()),
            None => e,
        }
    })?;
    check_shown(params, &planned.preview)?;
    let target = &planned.resolved.target.id;
    let mut summary = summary_lines(
        &format!("把库里的内容写进配置 {target}"),
        &planned.preview.files,
    );
    if planned.repairing {
        summary.insert(
            0,
            "配置记录损坏或丢失。先备份现有文件，再按知识库当前内容重建。".to_owned(),
        );
        if planned.overwrites_edit {
            summary.insert(1, "文件里有不是 Continuo 写的内容，会被换掉。".to_owned());
        }
    }
    let mut details = Vec::new();
    summary.extend(planned.connections);
    summary.extend(planned.linked);
    summary.extend(planned.tightened);
    summary.extend(planned.withdrawn);
    summary.extend(planned.due.iter().flat_map(grants::Due::summary));
    summary.extend(planned.stays);
    let live = effective_ops::ledger(ctx.env)?;
    if planned.repairing {
        for p in live.pins.iter().filter(|p| p.key.target == *target) {
            summary.push(format!(
                "你曾对「{}」选了不要或撤回过改动。重建会解除这个选择，写入知识库当前版本。",
                p.key.id
            ));
        }
    }
    let prior = live.landings.get(&planned.resolved.target.id);
    for m in &planned.resolved.target.mcp {
        let old = prior.and_then(|p| p.target.mcp.iter().find(|old| old.id == m.id));
        if old != Some(m) {
            crate::v2::secrets::grants::describe(&mut summary, &mut details, old, Some(m));
        }
    }
    // C4 tiers replace the batch-1 refusal: effects are confirmed on this machine (callers
    // that cannot confirm get `needs_local_confirmation`; `unknown` pauses).
    // Held copies and the ledger are Continuo's bookkeeping, written in the same batch.
    let mut changes = planned.changes;
    changes.changes.extend(planned.copies);
    let mut texts = effective::texts::Pending::default();
    if let Some(ledger) = planned.record {
        changes.changes.push(ledger.change);
        texts.extend(ledger.texts);
    }
    let rebuild = if planned.repairing {
        let previous = ctx
            .confirmed
            .and_then(|p| p.state.downcast_ref::<WritePlan>())
            .and_then(|p| p.rebuild.as_ref());
        let lock = ctx
            .lock
            .ok_or_else(|| Code::NotFound.err("没有这份配置记录"))?;
        let rebuild = writer(ctx).rebuild_plan(lock, target, &changes, previous)?;
        for (file, text) in &rebuild.backups {
            summary.push(format!(
                "{} 的完整备份在 {}",
                super::below_home(ctx.env.home(), file),
                super::below_home(ctx.env.home(), &text.path(ctx.env.paths()))
            ));
        }
        Some(rebuild)
    } else {
        None
    };
    Ok(Prepared {
        binding: planned.binding,
        effects: planned.preview.effects,
        summary,
        details,
        state: Box::new(WritePlan {
            rebuild,
            changes,
            texts,
            files: planned.preview.files,
            kept: Vec::new(),
            packages: Vec::new(),
            manual_steps: Vec::new(),
            reverts: None,
            due: planned.due,
            of: BTreeSet::new(),
        }),
    })
}

fn recovery(tx: &Tx) -> Option<Recovery> {
    (tx.writer.action != Recovery::None).then(|| tx.writer.action.clone())
}

/// Write `changes`. When the system refuses one of the nodes, the error says which, and whose.
fn write(
    ctx: &Ctx,
    lock: &TxLock,
    changes: &Changeset,
    rebuild: Option<Rebuild>,
) -> Result<Option<Receipt>> {
    let writer = writer(ctx).with_rebuild(rebuild);
    let readers = readers(changes, &writer.ownership()?);
    let placed = |e| ctx.env.adapters().placed(e, &readers);
    writer.apply(lock, changes).map_err(placed)
}

pub(super) fn apply_commit(
    ctx: &Ctx,
    tx: Tx,
    prepared: Prepared,
    _: Option<Confirmation>,
) -> Result<Value> {
    let mut plan: WritePlan = downcast(prepared)?;
    plan.texts.write(&tx.lock)?;
    if let Some(due) = plan.due.take() {
        due.fill(&tx.lock, &mut plan.changes.changes)?;
    }
    let receipt = {
        let _by_hand = tx.lock.by_hand();
        write(ctx, &tx.lock, &plan.changes, plan.rebuild)?
    };
    // Native files only: the ledger node and held copies are bookkeeping.
    let config = ctx.env.paths().config_dir();
    let mut backups = BTreeMap::new();
    if let Some(r) = receipt.as_ref().filter(|r| r.rebuilt.is_some()) {
        let writer = writer(ctx);
        for e in r.entries.iter().filter(|e| !e.path.starts_with(config)) {
            if let Some(path) = writer.original(e) {
                backups.insert(
                    super::below_home(ctx.env.home(), &e.path),
                    super::below_home(ctx.env.home(), &path),
                );
            }
        }
    }
    Ok(serde_json::to_value(Apply {
        backups,
        writes: receipt.as_ref().map_or(0, |r| {
            r.entries
                .iter()
                .filter(|e| e.written && !e.path.starts_with(config))
                .count()
        }),
        receipt: receipt.map(|r| r.id),
        files: plan.files,
        recovery: recovery(&tx),
        kept: tx
            .writer
            .kept
            .iter()
            .map(|path| super::below_home(ctx.env.home(), path))
            .collect(),
    })?)
}

/// The effective ledger as receipt `receipts[at]` left it: what the next write of the ledger
/// backed up, or the one there is now.
pub(super) fn ledger_after(
    writer: &Writer,
    receipts: &[Receipt],
    at: usize,
    path: &Path,
    now: &Option<NodeState>,
) -> Result<Option<NodeState>> {
    let writes = |r: &&Receipt| r.entries.iter().any(|e| e.written && e.path == path);
    match receipts[at + 1..].iter().find(writes) {
        Some(next) => writer.backed_up(&next.id, path),
        None => Ok(now.clone()),
    }
}

/// Continuo's own records that a rollback takes back only in part. What a write left in one is
/// read from the backup of the next write of it ([`ledger_after`], and the same for the grants).
pub(super) fn records(paths: &LocalPaths) -> [PathBuf; 2] {
    [effective::ledger_path(paths), grants::record_path(paths)]
}

/// Whether what undoing `receipt` reads is still stored.
pub(super) fn undoable(
    writer: &Writer,
    receipts: &[Receipt],
    receipt: &Receipt,
    records: &[PathBuf],
) -> bool {
    missing(writer, receipts, receipt, records).is_empty()
}

/// The receipts whose copies undoing `receipt` reads and that are not stored any more: its own
/// and, for each of the [`records`] it wrote, the one of the next write of that record.
fn missing<'a>(
    writer: &Writer,
    receipts: &'a [Receipt],
    receipt: &'a Receipt,
    records: &[PathBuf],
) -> BTreeSet<&'a str> {
    let mut out = BTreeSet::new();
    if !writer.restorable(receipt) {
        out.insert(receipt.id.as_str());
    }
    for record in records {
        // This receipt's own entry first, when it has one, then the next one.
        let mut writes = receipts
            .iter()
            .skip_while(|r| r.id != receipt.id)
            .filter_map(|r| {
                let mut entries = r.entries.iter();
                Some((r, entries.find(|e| e.written && e.path == *record)?))
            });
        if writes.next().is_some_and(|(r, _)| r.id == receipt.id) {
            let next = writes.next().filter(|(_, e)| !writer.has_backup(e));
            out.extend(next.map(|(r, _)| r.id.as_str()));
        }
    }
    out
}

/// Whether a copy that undoing `receipt` reads was cleared after its time, `stored` being when
/// each receipt was. One that is missing before that is lost: the write stays among those that
/// can be taken back, to say so.
pub(super) fn cleared(
    writer: &Writer,
    receipts: &[Receipt],
    receipt: &Receipt,
    records: &[PathBuf],
    stored: &BTreeMap<String, u64>,
) -> bool {
    (missing(writer, receipts, receipt, records).iter())
        .any(|id| stored.get(*id).is_some_and(|at| past(*at)))
}

/// When receipt `id` recorded landings in the effective ledger and a later write rewrote the
/// ledger since, the ledger as it is now with only those landings back at their state before
/// `id` (`Some(None)` when that is already the case). Held entries, pins, records and the
/// applied commit stay: they belong to the later rounds and keep asking first. `None` when the
/// ledger is still the one `id` wrote, so the plain inverse restores it.
fn rebased_ledger(
    ctx: &Ctx,
    writer: &Writer,
    id: &str,
) -> Result<Option<Option<(Ledger, effective::Staged)>>> {
    let paths = ctx.env.paths();
    let path = effective::ledger_path(paths);
    let receipts = writer.receipts()?;
    let Some(at) = receipts.iter().position(|r| r.id == id) else {
        return Ok(None);
    };
    if receipts[at].rebuilt.is_some() {
        // Restore native bytes only. Never reinstall an untrusted old ledger.
        return Ok(Some(None));
    }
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
    let wrote = ledger_after(writer, &receipts, at, &path, &loaded.node)?;
    if wrote.as_ref().map(NodeState::sha256) != entry.after {
        return Err(Code::ExternalChange.err("这台电脑的生效记录和那次写入对不上，什么都没退回"));
    }
    let before = Ledger::current(paths, &writer.backed_up(id, &path)?)?;
    let after = Ledger::current(paths, &wrote)?;
    before.check_unavailable(&after)?;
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
        rebased.available(t)?;
        match before.landings.get(t) {
            Some(landing) => {
                rebased.landings.insert(t.clone(), landing.clone());
                rebased.keep_landing_from(t, &before);
            }
            None => {
                rebased.landings.remove(t);
            }
        };
    }
    rebased.close_again(&before, &after);
    // Places whose last remains this receipt took away have them again.
    let again = |p: &&effective::Landing| {
        let mut others = after.left.iter().chain(&loaded.ledger.left);
        !others.any(|l| l.same_place(p))
    };
    rebased
        .left
        .extend(before.left.iter().filter(again).cloned());
    if rebased == loaded.ledger {
        return Ok(Some(None));
    }
    let staged = rebased.stage(paths, &loaded.node, &confidential(ctx)?)?;
    Ok(Some(Some((rebased, staged))))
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
/// rollbacks, were not rolled back, are neither library nor bookkeeping writes, and did more
/// than take permissions from other accounts.
pub(super) fn candidates<'a>(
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
            && !r.tightens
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
        .ok_or_else(|| Code::NotFound.err("没有可以退回的写入"))
}

/// A C4 round's receipt is undone as its apply record (`sync.undo_apply`): restoring its bytes
/// here would bypass the record and the pins, and move the ledger back with them.
fn undo_round(ctx: &Ctx, record: &str) -> Result<Prepared> {
    if record.is_empty() {
        return Err(Code::NotFound.err("那次同步没有写入任何内容，没有可撤回的改动"));
    }
    effective_ops::undo_record(ctx, record)
}

/// What `local.rollback` undoes for a request.
pub(super) enum Chosen {
    /// An ordinary receipt, restored byte for byte.
    Receipt(String),
    /// A C4 round, undone as its apply record.
    Round { receipt: String, record: String },
}

impl Chosen {
    pub(super) fn receipt(&self) -> &str {
        match self {
            Self::Receipt(id) | Self::Round { receipt: id, .. } => id,
        }
    }
}

/// An apply record that `local.rollback` may still undo for `target`.
pub(super) fn live_record(ledger: &Ledger, record: &str, target: Option<&str>) -> bool {
    ledger.record(record).is_some_and(|rec| {
        !rec.expired
            && rec.kind != RecordKind::Undo
            && rec.undo.is_none()
            && target.is_none_or(|t| rec.changes.iter().any(|c| c.key.target == t))
    })
}

/// The write `local.rollback` takes back when no receipt is named. One whose copies `cleared`
/// says are gone after their time is passed over.
pub(super) fn newest(
    receipts: &[Receipt],
    switches: &[SwitchReceipt],
    ledger: &Ledger,
    target: Option<&str>,
    repo: &Path,
    config: &Path,
    cleared: &dyn Fn(&Receipt) -> bool,
) -> Option<Chosen> {
    candidates(receipts, repo, config).find_map(|r| {
        let receipt = r.id.clone();
        match effective_ops::switch_owner(switches, &r.changeset) {
            // A takeover is reverted as a whole batch, never one receipt at a time.
            Some(SwitchOwner::Takeover) => None,
            // The newest live C4 record for this target is undone as a record.
            Some(SwitchOwner::Round(record)) => {
                live_record(ledger, &record, target).then_some(Chosen::Round { receipt, record })
            }
            None => (target.is_none_or(|t| reads(r, t)) && !cleared(r))
                .then_some(Chosen::Receipt(receipt)),
        }
    })
}

/// What `r` replaced was cleared after its time (`retention`), and what can be done instead.
fn expired(ctx: &Ctx, writer: &Writer, receipts: &[Receipt], r: &Receipt) -> crate::Error {
    let released = retention::released(receipts, &grants::record_path(ctx.env.paths()));
    let mut entries = r.entries.iter().enumerate();
    let secret = entries.any(|(index, e)| {
        !writer.has_backup(e) && released.contains(&(r.id.as_str(), index, Side::Before))
    });
    let again = "重新写入这份配置（命令行是 local.apply）";
    let (why, next) = match secret {
        true => (
            format!(
                "那次写入的文件里有允许使用的密钥。这样的备份只留 30 天。要把密钥从文件里拿掉，请取消许可\
                 （命令行是 secret.revoke）；要让文件回到知识库里的内容，{again}"
            ),
            "take the release back with secret.revoke, or write the landing with local.apply",
        ),
        false => (
            format!("要让文件回到知识库里的内容，{again}"),
            "write the landing with local.apply",
        ),
    };
    Code::NotFound
        .err(format!(
            "那次写入的备份已经到期，不能逐字节退回，什么都没改。{why}"
        ))
        .details(json!({"reason": "backup_expired", "receipt": r.id, "next": next}))
}

fn choose(ctx: &Ctx, writer: &Writer, params: &Value) -> Result<Chosen> {
    let repo = active(ctx.env)?.state.repo;
    let config = ctx.env.paths().config_dir().to_path_buf();
    let target = text(params, "target");
    let receipts = writer.receipts()?;
    let records = records(ctx.env.paths());
    let stored = writer.stored_at()?;
    let cleared = |r: &Receipt| cleared(writer, &receipts, r, &records, &stored);
    let Some(id) = text(params, "receipt") else {
        let ledger = effective_ops::ledger(ctx.env)?;
        let switches = writer.switch_receipts()?;
        let (repo, config) = (&repo, &config);
        let chosen = newest(
            &receipts, &switches, &ledger, target, repo, config, &cleared,
        );
        return chosen.ok_or_else(|| {
            let mut all = candidates(&receipts, repo, config);
            // Those of rounds and takeovers are not taken back from their copies.
            let own = |r: &&Receipt| {
                effective_ops::switch_owner(&switches, &r.changeset).is_none()
                    && target.is_none_or(|t| reads(r, t))
            };
            match all.find(own) {
                Some(r) => expired(ctx, writer, &receipts, r),
                None => Code::NotFound.err("没有可以退回的写入"),
            }
        });
    };
    // A named receipt must belong wholly to the named target.
    let named = receipts.iter().find(|r| r.id == id);
    if let Some(r) = named {
        if touches_library(r, &repo) {
            return Err(Code::NotFound.err("那次写的是知识库，不是 agent 的文件"));
        }
        if internal(r, &config) {
            return Err(Code::NotFound.err("那次写的是 Continuo 自己的记录，不是 agent 的文件"));
        }
        if r.tightens {
            return Err(
                Code::NotFound.err("那次只收紧了文件的权限，没有改内容；退回不会把权限放宽")
            );
        }
        match effective_ops::record_of_receipt(ctx.env, &r.changeset)? {
            Some(SwitchOwner::Round(record)) => {
                return Ok(Chosen::Round {
                    receipt: id.to_owned(),
                    record,
                })
            }
            Some(SwitchOwner::Takeover) => {
                return Err(
                    Code::NotFound.err("那次是交接，要全部还原到交接前（local.takeover_revert）")
                )
            }
            None => {}
        }
    }
    if let Some(t) = target {
        let owned = named.is_some_and(|r| {
            let mut readers = r
                .entries
                .iter()
                .flat_map(|e| &e.fragments)
                .flat_map(|f| &f.readers)
                .peekable();
            readers.peek().is_some() && readers.all(|reader| reader == t)
        });
        if !owned {
            return Err(Code::NotFound.err("那次写入不全是这份配置的"));
        }
    }
    if let Some(r) = named.filter(|r| cleared(r)) {
        return Err(expired(ctx, writer, &receipts, r));
    }
    Ok(Chosen::Receipt(id.to_owned()))
}

/// The landings receipt `receipts[at]` was the apply of, from what it changed in the ledger.
/// `None` when it did not write the ledger: a landing held back at what is approved already.
pub(super) fn applied(
    ctx: &Ctx,
    writer: &Writer,
    receipts: &[Receipt],
    at: usize,
    now: &Option<NodeState>,
) -> Result<Option<BTreeSet<String>>> {
    if let Some(target) = &receipts[at].rebuilt {
        return Ok(Some(BTreeSet::from([target.clone()])));
    }
    let path = effective::ledger_path(ctx.env.paths());
    let wrote = |e: &ReceiptEntry| e.written && e.path == path;
    if !receipts[at].entries.iter().any(wrote) {
        return Ok(None);
    }
    let before = Ledger::current(ctx.env.paths(), &writer.backed_up(&receipts[at].id, &path)?)?;
    let after = Ledger::current(
        ctx.env.paths(),
        &ledger_after(writer, receipts, at, &path, now)?,
    )?;
    before.check_unavailable(&after)?;
    let of = standing::touched(&before, &after)?;
    Ok((!of.is_empty()).then_some(of))
}

/// How landing `id` stands now, and how it would in `next`.
fn standings(
    now: &Ledger,
    next: &Ledger,
    takeover: &TakeoverState,
    id: &str,
) -> (Standing, Standing) {
    let landing = |l: &Ledger| l.landings.get(id).map(|l| l.instance.clone());
    let started = || now.started.iter().flatten().find(|(t, _)| *t == id);
    let place = landing(now)
        .or_else(|| landing(next))
        .or_else(|| started().map(|(_, at)| at.clone()));
    place.map_or((Standing::NotStarted, Standing::NotStarted), |at| {
        let of = |l: &Ledger| Standing::of(l, takeover, id, &at);
        (of(now), of(next))
    })
}

/// An ordinary receipt taken back.
pub(super) struct Inverse {
    settled: Settled,
    owned: Ownership,
    /// Landings that are not here any more and have something left behind with this again.
    left: BTreeSet<String>,
    /// Whose apply it was, or who reads what it wrote when the record does not say.
    of: BTreeSet<String>,
    /// The effective ledger as it is, and as the rollback leaves it.
    now: Ledger,
    after: Ledger,
    texts: effective::texts::Pending,
}

/// Says which file it is that a rollback finds changed.
fn changed_since(ctx: &Ctx, e: crate::Error) -> crate::Error {
    let e = super::at_home(ctx.env.home(), e);
    let details = e.details.as_ref().filter(|d| d["reason"].is_null());
    let Some(path) = details
        .and_then(|d| d["path"].as_str())
        .filter(|_| Code::ExternalChange.is(&e))
    else {
        return e;
    };
    let message = format!(
        "{path} 在那次写入以后又变过（手改过，或者后来又写过一次），所以这次没有恢复，什么都没改"
    );
    crate::Error { message, ..e }
}

/// The inverse of an ordinary receipt as it can be applied now, with the recorded ownership.
/// Places other landings came to read since stay with them (`shared`).
pub(super) fn inverse(ctx: &Ctx, writer: &Writer, id: &str) -> Result<Inverse> {
    // C3: a rollback never brings back an old native secret value; connections whose grant
    // changed are rebuilt from the verified earlier source, or the rollback pauses. Held copies
    // stay: they are content-addressed, may serve later landings, and a removed copy would
    // leave its directory behind for the next verification to refuse.
    let copies = held::root(ctx.env.paths());
    let unseen = |e: crate::Error| match writer.receipt(id) {
        Ok(Some(receipt)) if Code::OutOfScope.is(&e) || Code::ExternalChange.is(&e) => {
            changed_since(ctx, targets::veiled(ctx.env, &receipt, e))
        }
        _ => super::at_home(ctx.env.home(), e),
    };
    let (changes, rebased_after, mut texts) = match rebased_ledger(ctx, writer, id)? {
        None => (
            grants::rollback_plan_except(ctx.env, id, &|p| p.starts_with(&copies))
                .map_err(unseen)?,
            None,
            effective::texts::Pending::default(),
        ),
        // Later C4 rounds, decisions or undos rewrote the ledger since this apply: its node
        // stays too, and only the landings this apply recorded go back to what they were
        // before it.
        Some(ledger) => {
            let path = effective::ledger_path(ctx.env.paths());
            let mut plan =
                grants::rollback_plan_except(ctx.env, id, &|p| p == path || p.starts_with(&copies))
                    .map_err(unseen)?;
            let mut texts = effective::texts::Pending::default();
            let mut after = None;
            if let Some((rebased, staged)) = ledger {
                plan.changes.push(staged.change);
                texts = staged.texts;
                after = Some(rebased);
            }
            (plan, after, texts)
        }
    };
    let owned = writer.ownership()?;
    let receipts = writer.receipts()?;
    let at = receipts
        .iter()
        .position(|r| r.id == id)
        .ok_or_else(|| Code::NotFound.err("找不到那次写入的记录"))?;
    let path = effective::ledger_path(ctx.env.paths());
    let now = Ledger::load(ctx.env.paths(), writer)?;
    let after = match rebased_after {
        Some(after) => after,
        None => match changes.changes.iter().find(|c| c.path == path) {
            Some(change) => Ledger::current(ctx.env.paths(), &change.after)?,
            None => now.ledger.clone(),
        },
    };
    now.ledger.check_unavailable(&after)?;
    let mut settled = shared::settle(
        ctx,
        &receipts[at],
        changes,
        &owned,
        &now.ledger,
        &after,
        || {
            Ledger::current(
                ctx.env.paths(),
                &ledger_after(writer, &receipts, at, &path, &now.node)?,
            )
        },
    )?;
    let guard = ctx.env.guard();
    let read = |path: &Path| verify::read_node(guard, path);
    let host = ctx.env.adapters();
    let keep = keeping(ctx.env, &now.ledger, &owned, &host, &read, |there| {
        let then = after.landings.iter();
        *there = then.map(|(id, l)| (id, &l.instance)).collect();
    });
    let mut kept = grants::Kept::default();
    keep.strangers(&mut settled.changes, &mut kept)?;
    keep.restored(&after, &mut settled.changes, &mut kept)?;
    kept.all_written()?;
    keep.tell(&settled.changes, &mut kept);
    settled.stays.extend(kept.steps());
    // Something of a landing that leaves with this may stay.
    let leaves = |id: &String, l: &effective::Landing| {
        let then = after.landings.get(id);
        then.is_none_or(|then| then.moved_to(&l.instance))
    };
    let gone: Vec<_> = (now.ledger.landings.iter())
        .filter(|(id, l)| leaves(id, l))
        .map(|(_, l)| l.place())
        .collect();
    let mut next = after.clone();
    code_as_it_is(&mut next, &now.ledger);
    grants::carry(&mut next, &now.ledger);
    let (env, written) = (Some(ctx.env), &settled.changes);
    grants::settle(&mut next, &host, ctx.env.paths(), env, written);
    let recorded = left::after(&owned, &settled.changes);
    left::keep(&mut next, gone, &recorded, &ctx.env.adapters());
    let left = (settled.changes.changes.iter())
        .filter(|c| !c.path.starts_with(ctx.env.paths().config_dir()) && !c.is_noop())
        .flat_map(|c| c.fragments.iter().filter(|f| f.sha256.is_some()))
        .flat_map(|f| &f.readers)
        .filter(|r| !next.landings.contains_key(*r))
        .filter(|r| next.left.iter().any(|p| &p.target.id == *r))
        .cloned()
        .collect();
    if next != after {
        settled.changes.changes.retain(|c| c.path != path);
        let staged = next.stage(ctx.env.paths(), &now.node, &confidential(ctx)?)?;
        texts = staged.texts;
        settled.changes.changes.push(staged.change);
    }
    // Only a folder that really goes takes along what Finder left in it.
    swap::sweep(&mut settled.changes.changes, read)?;
    // What goes back may be older than the encryption of what it holds. Each change lists all
    // the file holds then, so what is on record now says nothing more.
    let written = &mut settled.changes;
    let private = confidential(ctx)?.tighten(written, &Ownership::new(), Reach::Written);
    settled.stays.extend(private);
    let instances = after.landings.values().map(|l| &l.instance);
    settled.changes.links = (ctx.env.adapters())
        .links(instances, &settled.changes)
        .map_err(|e| targets::led_away(ctx.env, e))?;
    let changes = &settled.changes;
    check_nodes(ctx, changes)?;
    // Taking an apply back is not one either: a landing the person gave back since is theirs,
    // also when only what is on record of it would go back.
    let wrote = applied(ctx, writer, &receipts, at, &now.node)?;
    let takeover = load_state(ctx.env.paths())?;
    let on_record = standing::touched(&now.ledger, &next)?;
    for id in on_record.iter().chain(wrote.iter().flatten()) {
        standings(&now.ledger, &next, &takeover, id).0.check(id)?;
    }
    standing::check_with(ctx.env.paths(), writer, changes, Some(&next))?;
    // A file goes back, or who has what does, or who writes a landing. A release that was taken
    // back does not.
    let config = ctx.env.paths().config_dir();
    let native = |c: &&FileChange| !c.path.starts_with(config);
    if changes
        .changes
        .iter()
        .filter(native)
        .all(FileChange::is_noop)
        && !changes.ownership_changed(&owned)
        && next.landings == now.ledger.landings
        && (&next.started, &next.resumed) == (&now.ledger.started, &now.ledger.resumed)
    {
        return Err(Code::NotFound.err("没有可以退回的写入"));
    }
    code_is_there(ctx, &now.ledger, &next)?;
    let readers = || {
        let fragments = receipts[at].entries.iter().flat_map(|e| &e.fragments);
        fragments.flat_map(|f| f.readers.clone()).collect()
    };
    Ok(Inverse {
        of: wrote.unwrap_or_else(readers),
        settled,
        owned,
        left,
        now: now.ledger,
        after: next,
        texts,
    })
}

/// A connection that is the same before and after keeps the library code it is approved with now:
/// that code was no part of what is rolled back, and it is what the library checkout has.
fn code_as_it_is(then: &mut Ledger, now: &Ledger) {
    for (id, landing) in &mut then.landings {
        let Some(now) = now.landings.get(id) else {
            continue;
        };
        for m in landing
            .target
            .mcp
            .iter()
            .filter(|m| now.target.mcp.contains(m))
        {
            let key = effective::slot_key(fx::Slot::Mcp, &m.id);
            if let Some(commit) = now.commits.get(&key) {
                landing.commits.insert(key, commit.clone());
            }
        }
    }
}

/// A rollback leaves the library checkout where it is. A connection that goes back to an
/// approval of other code would run what is there now all the same, so it does not go back.
fn code_is_there(ctx: &Ctx, now: &Ledger, then: &Ledger) -> Result<()> {
    let state = active(ctx.env)?.state;
    let staging = trusted_staging(ctx.env, &state);
    let Some(head) = staging.worktree_head(&state.repo)? else {
        return Ok(());
    };
    let odd = |l: &Ledger, at: &str| not_as_approved(&staging, &state.repo, ctx.env.home(), l, at);
    let back = &odd(then, &head)? - &odd(now, &head)?;
    let Some(first) = back.first() else {
        return Ok(());
    };
    let mut holding: Vec<_> = back
        .iter()
        .map(|k| Holding::item(k, "它退回以后批准的是以前的代码，知识库目录里已经是后来的"))
        .collect();
    let commit =
        (then.landings.get(&first.target)).and_then(|l| l.commit_of(first.slot, &first.id));
    if let Some(commit) = commit {
        let others = &odd(now, commit)? - &back;
        let why = "它在用知识库目录里现在的代码";
        holding.extend(others.iter().map(|k| Holding::item(k, why)));
    }
    Err(Code::Blocked
        .err("代码现在退不回去，所以这次没有撤回，什么都没改")
        .details(json!({
            "item": first.to_string(),
            "holding": holding,
            "next": "undo the later decision that accepted the new code first (sync.undo_apply), then roll this back",
        })))
}

/// Files of the agents only: the ledger node an apply recorded is reverted with it, but it is
/// bookkeeping.
fn native_files(
    ctx: &Ctx,
    changes: &Changeset,
    owned: &Ownership,
    confidential: Confidential,
) -> Vec<FileSummary> {
    let config = ctx.env.paths().config_dir();
    let mut files = Differ::new(ctx.env.home(), confidential).files(changes, owned);
    files.retain(|f| !f.path.starts_with(config));
    files
}

/// What a rollback brings back is new to the agent, whoever approved it once: commands, imports,
/// permission fields, scripts and connections are graded as `sync.undo_apply` grades them, from
/// the entries the landings go back to and from the bytes that will be there (§12.16).
fn returning(ctx: &Ctx, inverse: &Inverse, confidential: &Confidential) -> Result<Effects> {
    let Inverse {
        settled,
        owned,
        left,
        now,
        after,
        ..
    } = inverse;
    let config = ctx.env.paths().config_dir();
    let native = Changeset {
        changes: settled
            .changes
            .changes
            .iter()
            .filter(|c| !c.path.starts_with(config))
            .cloned()
            .collect(),
        links: Vec::new(),
        reverts: None,
    };
    let mut rest = transforms::derive_effects(&settled.changes, owned);
    rest.extend(settled.effects.clone());
    for id in left {
        rest.push(
            EffectKind::LayoutChange,
            None,
            format!("放回配置 {id} 移除时留下的内容。这台电脑当前用的这套配置里已没有它"),
        );
    }
    // What only goes on record is a decision like any other: the next round writes by it.
    let written: BTreeSet<&String> = (native.effective())
        .flat_map(|c| (c.fragments.iter()).chain(owned.get(&c.path).into_iter().flatten()))
        .flat_map(|f| &f.readers)
        .collect();
    let takeover = load_state(ctx.env.paths())?;
    for id in standing::touched(now, after)? {
        let (is, then) = standings(now, after, &takeover, &id);
        let closes = is == Standing::Open && then != Standing::Open;
        let said = match (closes, written.contains(&id)) {
            (true, _) => format!("配置 {id} 回到写入以前，以后不再自动写进去"),
            (_, false) => format!("配置 {id} 的文件不变，只把它的记录退回那次写入以前"),
            _ => continue,
        };
        rest.push(EffectKind::LayoutChange, None, said);
    }
    graded(
        &native,
        owned,
        entries(ctx, now, after)?,
        rest,
        confidential,
    )
}

/// `asked`: the landing the person named, when they did not name the receipt.
fn receipt_rollback(ctx: &Ctx, writer: &Writer, id: &str, asked: Option<&str>) -> Result<Prepared> {
    let inverse = inverse(ctx, writer, id)?;
    let confidential = confidential(ctx)?;
    // A rollback restores recorded bytes; it is authorized by its real effects (a deletion of a
    // file the apply created needs local confirmation).
    let mut effects = returning(ctx, &inverse, &confidential)?;
    let Inverse {
        settled,
        owned,
        of,
        after,
        texts,
        ..
    } = inverse;
    let whose = of.iter().map(String::as_str).collect::<Vec<_>>().join("、");
    if let Some(asked) = asked.filter(|asked| !of.contains(*asked)) {
        effects.push(
            EffectKind::LayoutChange,
            None,
            format!(
                "{asked} 用的文件最近一次由配置 {whose} 写入。要退回的是那一次，和 {asked} 自己的写入无关"
            ),
        );
    }
    let changes = settled.changes;
    let files = native_files(ctx, &changes, &owned, confidential);
    let mut details = vec![format!("那次写入的标识 {id}")];
    details.extend(settled.kept.iter().map(|k| {
        let targets: Vec<&str> = k.targets.iter().map(String::as_str).collect();
        let name = k.path.strip_prefix(ctx.env.home()).unwrap_or(&k.path);
        format!(
            "{} 留着不动，还在用的配置：{}",
            name.display(),
            targets.join("、")
        )
    }));
    let back = match files.iter().any(|f| f.change != Change::Unchanged) {
        true => "文件恢复成写入以前的样子",
        false => "只退回这台电脑上的记录",
    };
    let mut summary = summary_lines(&format!("退回配置 {whose} 的那次写入，{back}"), &files);
    summary.extend(changes.linked(ctx.env.home()));
    summary.extend(settled.stays.iter().cloned());
    // Exclude the serialized ledger bytes from the confirmation digest: apart texts pick a random
    // suffix per plan, so bind the logical ledger state instead.
    let ledger_at = effective::ledger_path(ctx.env.paths());
    let logical_changes = Changeset {
        changes: changes
            .changes
            .iter()
            .filter(|c| c.path != ledger_at)
            .cloned()
            .collect(),
        reverts: changes.reverts.clone(),
        links: changes.links.clone(),
    };
    Ok(Prepared {
        binding: ConfirmationBinding::new(
            "local.rollback",
            vec![id.to_owned()],
            before_digest(&changes, &owned)?,
            id,
            digest_json(&(logical_changes.digest()?, &after))?,
        ),
        effects,
        summary,
        details,
        state: Box::new(WritePlan {
            rebuild: None,
            changes,
            texts,
            files,
            kept: settled.kept,
            packages: settled.packages,
            manual_steps: settled.stays,
            reverts: Some(id.to_owned()),
            due: None,
            of,
        }),
    })
}

/// The landing whose last apply is to go back, when the request does not say which receipt.
fn asked(params: &Value) -> Option<&str> {
    text(params, "target").filter(|_| text(params, "receipt").is_none())
}

pub(super) fn rollback_prepare(ctx: &Ctx, params: &Value) -> Result<Prepared> {
    let writer = writer(ctx);
    let prepared = match choose(ctx, &writer, params)? {
        Chosen::Round { record, .. } => undo_round(ctx, &record)?,
        Chosen::Receipt(id) => receipt_rollback(ctx, &writer, &id, asked(params))
            .map_err(|e| later::named(ctx, Back::Receipt(&id), e))?,
    };
    let binding = prepared.binding.digest()?;
    if text(params, "plan").is_some_and(|p| p != binding) {
        return Err(Code::PlanChanged.err("预览以后情况又变了，请重新预览"));
    }
    Ok(prepared)
}

/// `local.rollback_preview`: what `local.rollback` would do for the same request. Nothing is
/// written; an unfinished transaction is reported, not recovered.
pub(super) fn rollback_preview(ctx: &Ctx, params: &Value) -> Result<Value> {
    let writer = writer(ctx);
    let chosen = choose(ctx, &writer, params)?;
    let (binding, effects, files, kept, packages, steps, of) = match &chosen {
        Chosen::Round { record, .. } => {
            if record.is_empty() {
                undo_round(ctx, record)?;
            }
            let owned = writer.ownership()?;
            let undo = effective_ops::undo_previews(ctx, std::slice::from_ref(record))?
                .pop()
                .ok_or_else(|| Code::Internal.err("one undo preview"))?
                .map_err(|e| later::named(ctx, Back::Record(record), e))?;
            let files = native_files(ctx, &undo.native, &owned, confidential(ctx)?);
            let steps = undo.manual_steps;
            let ledger = effective_ops::ledger(ctx.env)?;
            let of = ledger.record(record).into_iter().flat_map(|r| &r.changes);
            let of = of.map(|c| c.key.target.clone()).collect();
            let (binding, effects) = (undo.binding, undo.effects);
            (
                binding,
                effects,
                files,
                Vec::new(),
                undo.packages,
                steps,
                of,
            )
        }
        Chosen::Receipt(id) => {
            let prepared = receipt_rollback(ctx, &writer, id, asked(params))
                .map_err(|e| later::named(ctx, Back::Receipt(id), e))?;
            let binding = prepared.binding.digest()?;
            let effects = prepared.effects.clone();
            let plan: WritePlan = downcast(prepared)?;
            let WritePlan {
                files,
                kept,
                packages,
                manual_steps,
                of,
                ..
            } = plan;
            (binding, effects, files, kept, packages, manual_steps, of)
        }
    };
    let mut out = json!({
        "receipt": chosen.receipt(),
        "targets": of,
        "binding": binding,
        "effects": effects,
        "files": files,
        "kept": kept,
        "kept_packages": packages,
        "manual_steps": steps,
    });
    if let Chosen::Round { record, .. } = &chosen {
        out["record"] = json!(record);
    }
    Ok(out)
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
    plan.texts.write(&tx.lock)?;
    let receipt = write(ctx, &tx.lock, &plan.changes, None)?
        .ok_or_else(|| Code::Internal.err("这次退回没有写任何内容"))?;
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
        manual_steps: plan.manual_steps,
    })?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_encryption_cleanup_is_never_an_ordinary_rollback() {
        let receipt = |id: &str, path: &str| Receipt {
            id: id.into(),
            changeset: id.into(),
            writes: 1,
            entries: vec![ReceiptEntry {
                path: path.into(),
                before: Some("plain".into()),
                after: None,
                before_mode: None,
                after_mode: None,
                backup: None,
                baseline: None,
                written: true,
                fragments: vec![],
            }],
            reverts: None,
            rebuilt: None,
            tightens: false,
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

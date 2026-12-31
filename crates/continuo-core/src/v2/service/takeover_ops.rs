//! C5 operations (D1): `local.takeover_preview`, `local.takeover`, `local.takeover_revert_preview`,
//! `local.takeover_revert`, and what the service asks takeover for elsewhere: recovery of an
//! interrupted takeover or revert journal, recording legacy write-back during a sync, and the
//! read-only takeover state in `local.status`.
//!
//! Every call builds one `takeover::Takeover` over this machine's trusted state: the approved
//! `main` and layout (`targets::Approved`, so an unreviewed worktree never reaches C5), the
//! writer, the built-in adapter host, the active worktree, and `ServiceHooks` that resolve
//! landings from an isolated export of the approved commit (`targets::landings_at`). Legacy
//! entries are the five manual-only ones (`ManualOnlyLegacy`): Continuo never stops, edits or
//! claims to disable an earlier tool. Confirmation goes through the service pipeline with the
//! preview's own binding; C5 checks the proof again under the lock before anything moves.
use super::{
    effective_ops, handlers, import_ops, onlookers,
    repo_ops::{downcast, text},
    state::{active, expand_path, trusted_staging, RepoState},
    targets, Ctx, Prepared, ServiceEnv, Tx,
};
use crate::{
    v2::{
        adapter::onlookers::Onlooker,
        contract::{
            caller::Origin, error::Code, Changeset, Confirmation, Instance, Ownership, TxLock,
        },
        effective::{exec, standing::Standing, Ledger},
        import::batch,
        layout::single::Selection,
        secrets::grants,
        takeover::store::load_state,
        takeover::{
            self, store::RevertIncomplete, tool_of, Blocker, BlockerKind, CopyChoice,
            LandingReadiness, LegacyController, ManualOnlyLegacy, Takeover, TakeoverLanding,
            Without, WritebackAlert, WritebackReport, NOT_YET,
        },
        writer::Writer,
    },
    Result,
};
use serde_json::{json, Value};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};

/// What C5 asks of the integrator, answered from this machine's approved state.
/// Commit and layout are read when C5 asks for them: recovery and write-back detection never
/// need them, and must still run when an interruption left the worktree off `main`.
struct ServiceHooks<'a> {
    env: &'a ServiceEnv,
    lock: &'a TxLock,
    state: &'a RepoState,
    selection: Option<Selection>,
    local: Option<String>,
    chosen: Chosen,
    /// Landings of the commit last asked for that did not come out, with the reason.
    failed: RefCell<Vec<targets::Failed>>,
    /// Every landing the layout of that commit has.
    listed: RefCell<BTreeMap<String, Instance>>,
}

/// What the person chose for places the preview could not decide by itself.
#[derive(Default, Clone)]
struct Chosen {
    /// Links to have moved away.
    replace_links: BTreeSet<PathBuf>,
    /// Agents to go on without.
    skip: BTreeSet<String>,
    copies: BTreeMap<PathBuf, CopyChoice>,
    restore: BTreeSet<PathBuf>,
}

impl ServiceHooks<'_> {
    /// Whether `agent`, which has these landings, is on this machine: its program or its own
    /// configuration. What nobody can look at, and a root nobody can work out yet, may have it.
    fn installed<'l>(
        &self,
        agent: &str,
        landings: impl Iterator<Item = Option<&'l PathBuf>>,
    ) -> bool {
        let Some(roots) = landings.map(Option::<&PathBuf>::cloned).collect() else {
            return true;
        };
        !self.env.adapters().not_here(agent)
            || import_ops::configured(self.env, agent, roots).unwrap_or(true)
    }
}

/// What stops a landing of an agent that is on this machine, and what to do about it.
fn stopped(landing: &targets::Failed, name: &str) -> String {
    let id = &landing.id;
    let details = landing.error.details.as_ref();
    let list = |value: &Value| -> String {
        let items = value.as_array().into_iter().flatten();
        items
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join("、")
    };
    if let Some(files) = details.map(|d| list(&d["shadowed_by"])) {
        if !files.is_empty() {
            return format!(
                "配置 `{id}` 暂停写入：{name} 会改读 {files}，不读 Continuo 写的那份。先清空或移走它，再重新预览"
            );
        }
    }
    if let Some(missing) = details.map(|d| list(&d["status"]["missing"])) {
        if !missing.is_empty() {
            return format!(
                "配置 `{id}` 用到的文件夹在这台电脑上还没填：{missing}。先到设置里的「这台电脑用什么」填好"
            );
        }
    }
    if let Some(dir) = targets::missing_directory(&landing.error) {
        return format!(
            "这台电脑上有 {name}，但配置 `{id}` 的目录 {dir} 现在不在。移走了的，放回来；还没用过的，先运行一次 {name}；配置在别处的，到知识库改这套配置里的目录。再重新预览"
        );
    }
    if Code::NotFound.is(&landing.error) {
        return format!(
            "这台电脑上有 {name}，但配置 `{id}` 的目录里没有它的配置。先运行一次 {name}，再重新预览；配置在别处的，到知识库改这套配置里的目录"
        );
    }
    let reason = match details.and_then(|d| d["status"]["reason"].as_str()) {
        Some(reason) => reason,
        None if landing.disabled => "这台电脑已停用它。要交给 Continuo，请先重新启用",
        None => &landing.error.message,
    };
    format!("配置 `{id}`（{name}）现在无法交接：{reason}")
}

impl takeover::Hooks for ServiceHooks<'_> {
    fn commit(&self) -> Result<String> {
        Ok(targets::Approved::load(self.env)?.head)
    }

    fn layout(&self) -> Result<String> {
        let approved = targets::Approved::load(self.env)?;
        let view = approved.view()?;
        Ok(approved.expansion(self.env, &view)?.layout)
    }

    fn landings(&self, commit: &str) -> Result<Vec<TakeoverLanding>> {
        let Some(selection) = &self.selection else {
            return Ok(Vec::new());
        };
        let landed = targets::landed_at(self.env, self.lock, self.state, selection, commit)?;
        let ledger = super::effective_ops::ledger(self.env)?;
        let taken = load_state(self.env.paths())?;
        let mut out: Vec<TakeoverLanding> = landed
            .ready
            .into_iter()
            .map(|mut r| {
                let standing = Standing::of(&ledger, &taken, &r.target.id, &r.instance);
                r.keep(&ledger, standing == Standing::GivenBack);
                let readiness = match r.incomplete() {
                    Some(reason) => LandingReadiness::Blocked { reason },
                    None => LandingReadiness::Ready,
                };
                TakeoverLanding {
                    readiness,
                    unreadable: r.left_out(),
                    kept: r.kept,
                    ..TakeoverLanding::ready(r.instance, r.target)
                }
            })
            .collect();
        // An encrypted entry this machine cannot open stops its landing with the reason,
        // instead of the landing silently missing.
        out.extend(landed.unopened.into_iter().map(|u| TakeoverLanding {
            instance: u.instance,
            target: u.target,
            readiness: LandingReadiness::Blocked {
                reason: u.error.message,
            },
            unreadable: Vec::new(),
            kept: BTreeMap::new(),
        }));
        // Nor one whose skills directory cannot be written.
        out.extend(landed.unplaced.into_iter().map(|u| TakeoverLanding {
            readiness: LandingReadiness::Blocked {
                reason: targets::unplaced(&u.error).unwrap_or(u.error.message),
            },
            instance: u.instance,
            target: u.target,
            unreadable: Vec::new(),
            kept: BTreeMap::new(),
        }));
        // A folder alone is not an agent: its landing is not one to take over.
        self.listed.replace(landed.listed);
        let mut failed = landed.failed;
        for agent in self.required_agents() {
            let own = |l: &&TakeoverLanding| l.instance.agent == agent;
            let homes = out.iter().filter(own).map(|l| Some(&l.instance.home));
            let others = failed.iter().filter(|f| f.agent == agent);
            if self.installed(&agent, homes.chain(others.map(|f| f.home.as_ref()))) {
                continue;
            }
            for l in out.extract_if(.., |l| l.instance.agent == agent) {
                failed.push(targets::Failed {
                    id: l.target.id,
                    agent: l.instance.agent,
                    home: Some(l.instance.home),
                    disabled: false,
                    error: Code::NotFound.err("this agent was not found"),
                });
            }
        }
        self.failed.replace(failed);
        Ok(out)
    }

    fn without(&self, agent: &str) -> Result<Without> {
        let failed = self.failed.borrow();
        let own: Vec<_> = failed.iter().filter(|f| f.agent == agent).collect();
        if !self.installed(agent, own.iter().map(|f| f.home.as_ref())) {
            return Ok(Without::NotInstalled {
                targets: own.iter().map(|f| f.id.clone()).collect(),
                away: (own.iter())
                    .filter_map(|f| targets::missing_directory(&f.error))
                    .map(str::to_owned)
                    .collect(),
            });
        }
        let name = takeover::agent_name(agent);
        // Taken off this machine, and its configuration is what is left.
        let leftover = self
            .env
            .adapters()
            .not_here(agent)
            .then(|| own.iter().map(|f| f.id.clone()).collect());
        let reasons: Vec<String> = own.iter().map(|f| stopped(f, &name)).collect();
        Ok(match &own[..] {
            [first, ..] => Without::Blocked {
                target: Some(first.id.clone()),
                detail: reasons.join("；"),
                leftover,
            },
            [] => Without::Blocked {
                target: None,
                detail: format!(
                    "缺少必要的 agent 配置：{agent}。这台电脑上有 {name}，还没接进这套配置。先在 Agent 页选「接上新装的 agent」，接进来后再预览"
                ),
                leftover,
            },
        })
    }

    fn onlookers(
        &self,
        taken: &BTreeSet<String>,
        ledger: &Ledger,
        owned: &Ownership,
    ) -> Result<Vec<Onlooker>> {
        let places = onlookers::places(&self.listed.borrow(), ledger, |id| taken.contains(id));
        onlookers::onlookers(self.env, places, owned)
    }

    fn approved_sources(&self, repo_id: &str) -> Result<Vec<PathBuf>> {
        Ok(batch::sources(self.lock, repo_id)?.into_iter().collect())
    }

    fn replace_links(&self) -> BTreeSet<PathBuf> {
        self.chosen.replace_links.clone()
    }

    fn skip(&self) -> BTreeSet<String> {
        self.chosen.skip.clone()
    }

    fn copies(&self) -> BTreeMap<PathBuf, CopyChoice> {
        self.chosen.copies.clone()
    }

    fn due(&self, opening: &BTreeSet<String>) -> Result<Option<grants::Due>> {
        handlers::due(self.env, opening)
    }

    fn undo(&self, writer: &Writer, receipt: &str) -> Result<Changeset> {
        let mut plan = writer.rollback_plan(receipt)?;
        grants::undone(self.env, receipt, &mut plan)?;
        Ok(plan)
    }

    fn restore(&self) -> BTreeSet<PathBuf> {
        self.chosen.restore.clone()
    }

    fn legacy(&self) -> &dyn LegacyController {
        &ManualOnlyLegacy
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

/// Run `f` with the takeover coordinator of this machine under `lock`.
fn with_takeover<T>(
    env: &ServiceEnv,
    lock: &TxLock,
    f: impl FnOnce(&Takeover<'_>) -> Result<T>,
) -> Result<T> {
    with_choices(env, lock, Chosen::default(), f)
}

/// [`with_takeover`] with what the person chose.
fn with_choices<T>(
    env: &ServiceEnv,
    lock: &TxLock,
    chosen: Chosen,
    f: impl FnOnce(&Takeover<'_>) -> Result<T>,
) -> Result<T> {
    let active = active(env)?;
    let staging = trusted_staging(env, &active.state);
    let writer = Writer::new(env.paths());
    let host = env.adapters();
    let hooks = ServiceHooks {
        env,
        lock,
        state: &active.state,
        selection: active.local.as_ref().map(|l| l.selection.clone()),
        local: active.local.as_ref().map(|l| l.text.clone()),
        chosen,
        failed: RefCell::default(),
        listed: RefCell::default(),
    };
    let takeover = Takeover {
        paths: env.paths(),
        guard: env.guard(),
        staging: &staging,
        writer: &writer,
        host: &host,
        worktree: &active.state.repo,
        hooks: &hooks,
        now: now(),
    };
    f(&takeover)
}

/// The service's lock during the second `prepare`, a short one of its own otherwise.
fn locked<T>(ctx: &Ctx, f: impl FnOnce(&TxLock) -> Result<T>) -> Result<T> {
    match ctx.lock {
        Some(lock) => f(lock),
        None => {
            // A machine without a library has nothing to take over; taking the lock would
            // create state for it.
            active(ctx.env)?;
            let own = ctx.env.lock()?;
            f(&own)
        }
    }
}

/// `replace_links` and `skip`: nobody but the person may let a link go that could not be
/// checked, or go on without an agent.
fn chosen(ctx: &Ctx, params: &Value) -> Result<Chosen> {
    let skip = params["skip"].as_array().into_iter().flatten();
    let chosen = Chosen {
        replace_links: paths(ctx, &params["replace_links"])?.into_iter().collect(),
        skip: skip.filter_map(Value::as_str).map(str::to_owned).collect(),
        ..Chosen::default()
    };
    let any = !chosen.replace_links.is_empty() || !chosen.skip.is_empty();
    if any && matches!(ctx.caller.origin(), Origin::Mcp | Origin::Background) {
        return Err(Code::NeedsLocalConfirmation.err(
            "only the person at this machine can choose links to move away or agents to skip",
        ));
    }
    Ok(chosen)
}

/// `local.takeover_preview`: the single page to confirm, or what blocks it.
pub(super) fn preview(ctx: &Ctx, params: &Value) -> Result<Value> {
    let chosen = chosen(ctx, params)?;
    locked(ctx, |lock| {
        with_choices(ctx.env, lock, chosen, |t| {
            Ok(serde_json::to_value(t.preview()?)?)
        })
    })
    .map_err(|e| effective_ops::named(ctx, e))
}

/// The plan the person previewed; `execute` checks it against the proof again under the lock.
struct Plan {
    digest: String,
    chosen: Chosen,
}

pub(super) fn takeover_prepare(ctx: &Ctx, params: &Value) -> Result<Prepared> {
    let chosen = chosen(ctx, params)?;
    let preview = locked(ctx, |lock| {
        with_choices(ctx.env, lock, chosen.clone(), |t| t.preview())
    })
    .map_err(|e| effective_ops::named(ctx, e))?;
    if !preview.ready {
        let silent = |b: &Blocker| b.kind == BlockerKind::AgentSilent;
        if preview.blockers.iter().any(silent) {
            return Err(ctx.env.probes().no_answer());
        }
        return Err(preview.refused(NOT_YET));
    }
    let binding = preview
        .binding
        .clone()
        .ok_or_else(|| Code::Blocked.err("the takeover preview has no binding to confirm"))?;
    if text(params, "plan") != Some(preview.plan.as_str()) {
        return Err(Code::PlanChanged
            .err("the takeover changed since it was previewed; preview again")
            .details(json!({"plan": preview.plan})));
    }
    Ok(Prepared {
        binding,
        effects: preview.effects,
        summary: preview.summary,
        details: [format!("交接用的提交 {}", preview.commit)]
            .into_iter()
            .chain(preview.resources.iter().flat_map(repeats))
            .collect(),
        state: Box::new(Plan {
            digest: preview.plan,
            chosen,
        }),
    })
}

pub(super) fn takeover_commit(
    ctx: &Ctx,
    tx: Tx,
    prepared: Prepared,
    confirmation: Option<Confirmation>,
) -> Result<Value> {
    let Plan { digest, chosen } = downcast(prepared)?;
    let proof = confirmation.ok_or_else(|| {
        Code::NeedsLocalConfirmation.err("a takeover is always confirmed locally")
    })?;
    with_choices(ctx.env, &tx.lock, chosen, |t| {
        Ok(serde_json::to_value(t.execute(&tx.lock, &digest, &proof)?)?)
    })
}

/// Every text a takeover takes out of `file` because the library has it.
fn repeats(file: &takeover::ResourcePreview) -> impl Iterator<Item = String> + '_ {
    file.imported_duplicates.iter().map(|r| {
        let text = match &r.text {
            Some(text) => format!("原文：{text}"),
            None => "原文在知识库里是加密的，不显示".into(),
        };
        format!(
            "在 {} 里删掉 {} 处笔记「{}」的原文。{text}",
            file.path.display(),
            r.places,
            r.note
        )
    })
}

fn paths(ctx: &Ctx, list: &Value) -> Result<Vec<PathBuf>> {
    list.as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|p| expand_path(ctx.env, p))
        .collect()
}

/// The requested batch, the inconsistent files to leave as they are and those to have as they
/// were, and what a link with an edited copy is to show.
fn revert_request(ctx: &Ctx, params: &Value) -> Result<Batch> {
    let copies = params["copies"].as_object().into_iter().flatten();
    let copies = copies.map(|(link, choice)| {
        let choice = serde_json::from_value(choice.clone())?;
        Ok((expand_path(ctx.env, link)?, choice))
    });
    Ok(Batch {
        id: text(params, "batch").unwrap_or_default().to_owned(),
        keep: paths(ctx, &params["keep"])?,
        chosen: Chosen {
            copies: copies.collect::<Result<_>>()?,
            restore: paths(ctx, &params["restore"])?.into_iter().collect(),
            ..Chosen::default()
        },
    })
}

/// `local.takeover_revert_preview`: what giving the batch back would do with that `keep`, or
/// which files are in the way. Nothing is recorded, not even that they are.
pub(super) fn revert_preview(ctx: &Ctx, params: &Value) -> Result<Value> {
    let Batch { id, keep, chosen } = revert_request(ctx, params)?;
    locked(ctx, |lock| {
        with_choices(ctx.env, lock, chosen, |t| {
            Ok(serde_json::to_value(t.preview_revert(&id, &keep)?)?)
        })
    })
}

/// How the batch an interrupted write belongs to is finished: the files somebody changed since,
/// each to `keep` or, when `restorable`, to `restore`, and the links to choose `copies` for.
pub(super) fn way_out(env: &ServiceEnv, lock: &TxLock, batch: &str) -> Result<Value> {
    let shown = with_takeover(env, lock, |t| t.preview_revert(batch, &[]))?;
    Ok(json!({
        "batch": batch,
        "paths": shown.external_conflicts,
        "restorable": shown.restorable,
        "edited_copies": shown.edited_copies,
        "next": "local.takeover_revert_preview for this batch, then local.takeover_revert",
    }))
}

struct Batch {
    id: String,
    keep: Vec<PathBuf>,
    chosen: Chosen,
}

pub(super) fn revert_prepare(ctx: &Ctx, params: &Value) -> Result<Prepared> {
    let request = revert_request(ctx, params)?;
    let (batch, keep) = (&request.id, &request.keep);
    let preview = locked(ctx, |lock| {
        with_choices(ctx.env, lock, request.chosen.clone(), |t| {
            t.preview_revert(batch, keep)
        })
    })?;
    if !preview.ready {
        let e = match preview.only_unwritable() {
            Some(e) => e,
            None => {
                Code::ExternalChange.err("交接以后有文件被改过，怕丢改动，什么都没写，先处理它们")
            }
        };
        return Err(e
            .details(json!({
                "batch": batch,
                "unwritable": preview.unwritable,
                "paths": preview.external_conflicts.iter()
                    .filter(|p| !preview.kept.contains(p) && !preview.replaced.contains(p))
                    .collect::<Vec<_>>(),
                "restorable": preview.restorable,
                "edited_copies": preview.edited_copies,
                "summary": preview.summary,
                "next": "先把这些文件恢复成交接前或刚交接完的样子，写不了的先解开。也可以选「保留现状」（写进 keep），列在 restorable 里的还可选「先备份，再恢复到交接前」（写进 restore）。edited_copies 里的每一份，在 copies 里写明它的链接用改过的还是原来的。再看一次还原预览（local.takeover_revert_preview）",
            })));
    }
    let binding = preview
        .binding
        .clone()
        .ok_or_else(|| Code::Blocked.err("the revert preview has no binding to confirm"))?;
    if text(params, "plan").is_some_and(|p| p != preview.plan) {
        return Err(Code::PlanChanged
            .err("预览以后情况又变了，请重新预览")
            .details(json!({"plan": preview.plan})));
    }
    Ok(Prepared {
        binding,
        effects: preview.effects,
        summary: preview.summary,
        details: preview
            .restore_paths
            .iter()
            .map(|p| format!("恢复 {}", p.display()))
            .chain([
                format!("交接批次 {batch}"),
                format!("备份 {}", preview.backup_path.display()),
            ])
            .collect(),
        state: Box::new(request),
    })
}

pub(super) fn revert_commit(
    ctx: &Ctx,
    tx: Tx,
    prepared: Prepared,
    confirmation: Option<Confirmation>,
) -> Result<Value> {
    let Batch { id, keep, chosen } = downcast(prepared)?;
    let proof = confirmation
        .ok_or_else(|| Code::NeedsLocalConfirmation.err("全部还原到交接前要在这台电脑上确认"))?;
    let mut out = with_choices(ctx.env, &tx.lock, chosen, |t| {
        Ok(serde_json::to_value(
            t.revert(&tx.lock, &id, &keep, &proof)?,
        )?)
    })?;
    if let Some(round) = catch_up(ctx.env, &tx.lock)? {
        out["apply"] = round;
    }
    Ok(out)
}

/// The one round after a revert: it took the active worktree back to before the takeover, and
/// everything else on this machine reads the library's latest commit. The landings that were
/// given back are not written. A round that fails does not undo the revert, and the next sync
/// runs it again; `None` when no revert is waiting for one.
pub(super) fn catch_up(env: &ServiceEnv, lock: &TxLock) -> Result<Option<Value>> {
    if !takeover::store::load_state(env.paths())?.catch_up {
        return Ok(None);
    }
    // An agent nobody asked yet is asked once the lock is free; whoever recovers comes back in
    // the same call.
    for agent in super::effective_ops::agents(env) {
        env.probes().ask(&agent, env.guard());
    }
    if !env.probes().needed().is_empty() {
        return Ok(None);
    }
    let run = || -> Result<Value> {
        let active = active(env)?;
        let staging = trusted_staging(env, &active.state);
        let head = staging
            .head()?
            .ok_or_else(|| Code::NotFound.err("no staging history"))?;
        crate::v2::secrets::publish::settled(env, &head)?;
        // Only what was live or reviewed here: another tip waits for the person, as in a sync.
        if !staging.reviewed(&head) && !staging.is_trusted_tip(&head)? {
            return Err(Code::Blocked
                .err("review the unrecognized staging tip before syncing")
                .details(json!({"commit": head, "next": "sync.repair"})));
        }
        super::effective_ops::round(env, lock, &head, None)
    };
    let report = run().unwrap_or_else(|e| json!({"error": e}));
    takeover::store::caught_up(lock)?;
    Ok(Some(report))
}

/// Startup recovery under the service's lock: an interrupted takeover or revert journal is
/// finished or rolled back by C5 (which runs the writer's recovery itself) before anything else
/// is planned. Nothing happens when no takeover journal is pending.
pub(super) fn recover(env: &ServiceEnv, lock: &TxLock) -> Result<Option<Value>> {
    if takeover::store::load_state(env.paths())?.pending.is_none() {
        return Ok(None);
    }
    let outcome = with_takeover(env, lock, |t| t.recover(lock))?;
    Ok(outcome.map(|o| serde_json::to_value(o)).transpose()?)
}

/// The batch only `local.takeover_revert` goes on with ([`Takeover::stopped`]).
pub(super) fn unsettled(env: &ServiceEnv, lock: &TxLock) -> Result<Option<String>> {
    Ok(cut_off(env, lock)?.map(|r| r.batch_id))
}

/// The same with the files somebody changed since.
pub(super) fn cut_off(env: &ServiceEnv, lock: &TxLock) -> Result<Option<RevertIncomplete>> {
    let state = takeover::store::load_state(env.paths())?;
    if state.pending.is_none() {
        return Ok(state.revert_incomplete);
    }
    with_takeover(env, lock, |t| t.stopped())
}

/// Record legacy write-back after a takeover (sync path): alerts and paused landings.
/// `None` before any takeover on this machine.
pub(super) fn writeback(env: &ServiceEnv, lock: &TxLock) -> Result<Option<Value>> {
    let state = takeover::store::load_state(env.paths())?;
    if state.active_batch.is_none() && state.writeback_alerts.is_empty() {
        return Ok(None);
    }
    let report = with_takeover(env, lock, |t| t.detect_writeback(lock))?;
    Ok(Some(named(&report)?))
}

/// Where an earlier tool wrote again what the landing `target` has, as it stands now: the file,
/// the tool and how a person stops it.
pub(super) fn written_back(
    ctx: &Ctx,
    target: &str,
) -> Result<BTreeSet<(PathBuf, &'static str, &'static str)>> {
    let state = takeover::store::load_state(ctx.env.paths())?;
    if state.active_batch.is_none() && state.writeback_alerts.is_empty() {
        return Ok(BTreeSet::new());
    }
    let report = locked(ctx, |lock| with_takeover(ctx.env, lock, |t| t.writeback()))?;
    let its = |a: &&WritebackAlert| a.targets.iter().any(|t| t == target);
    let named = report.alerts.iter().filter(its).map(|a| {
        let (tool, stop) = tool_of(&a.marker);
        (a.path.clone(), tool, stop)
    });
    Ok(named.collect())
}

/// The report with the tool that left each marker and how a person stops it.
fn named(report: &WritebackReport) -> Result<Value> {
    let mut out = serde_json::to_value(report)?;
    let rows = out["alerts"].as_array_mut().into_iter().flatten();
    for (row, alert) in rows.zip(&report.alerts) {
        let (tool, stop) = tool_of(&alert.marker);
        row["tool"] = json!(tool);
        row["stop"] = json!(stop);
    }
    Ok(out)
}

/// The takeover part of `local.status`, read only: write-back as it stands now, the batch that
/// is live and the one whose revert is unfinished. `None` before any takeover on this machine.
pub(super) fn status(env: &ServiceEnv, lock: &TxLock) -> Result<Option<Value>> {
    let state = takeover::store::load_state(env.paths())?;
    let stopped = with_takeover(env, lock, |t| t.stopped())?;
    if state.batches.is_empty() && stopped.is_none() && !state.lost {
        return Ok(None);
    }
    let mut out = named(&with_takeover(env, lock, |t| t.writeback())?)?;
    out["active"] = json!(state
        .active_batch
        .as_deref()
        .and_then(|id| state.batch(id))
        .map(|b| json!({
            "batch_id": b.batch_id,
            "layout": b.layout,
            "targets": b.targets,
            "created_at": b.created_at,
            "backup_path": b.backup_path,
        })));
    let ledger = super::effective_ops::ledger(env)?;
    out["given_back"] = json!(state
        .given_back
        .iter()
        .filter(|g| ledger.gave_back(g))
        .map(|g| json!({"target": g.target, "batch_id": g.batch_id, "at": g.at}))
        .collect::<Vec<_>>());
    let edited = with_takeover(env, lock, |t| t.edited_copies())?;
    if !edited.is_empty() {
        out["edited_copies"] = json!(edited);
    }
    if state.lost {
        out["lost"] = json!(true);
    }
    out["revert_incomplete"] = json!(stopped.map(|r| json!({
        "batch_id": r.batch_id,
        "reason": r.reason,
        "paths": r.paths,
        "recorded_at": r.recorded_at,
    })));
    Ok(Some(out))
}

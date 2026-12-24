//! C1 service operations. A join has two independent reviews. The first can
//! fetch objects into isolation only. Neither prompt holds a transaction lock.
use super::{
    recover,
    repo_ops::{check_target, downcast, text},
    state::{
        checked, expand_path, remote_dir, staging, trusted_staging, PendingImport, RemoteState,
        RepoState,
    },
    Ctx, Prepared, Tx,
};
use crate::{
    v2::{
        contract::{
            api::Init, authorize_with, confirm, sha256_hex, Code, Confirm, Confirmation,
            EffectKind, Effects, RepoBlob, RepoChangeset, RepoFileChange, TxLock,
        },
        git::{
            control::safe_relative,
            publish::{
                local_remote_path, Drafts, PathRepair, RemotePlan, Repair, RepairPlan, Row,
                SkipPlan, Staging,
            },
        },
        secrets::publish::{enrollment_steps, review_join, GiveUp, NewRecord, Vault, ENROLL},
    },
    Result,
};
use serde_json::{json, Value};
use std::collections::BTreeMap;

fn locked<T>(ctx: &Ctx, f: impl FnOnce(&TxLock) -> Result<T>) -> Result<T> {
    match ctx.lock {
        Some(lock) => f(lock),
        None => f(&ctx.env.lock()?),
    }
}

fn state(ctx: &Ctx) -> Result<RepoState> {
    let state = RepoState::load(ctx.env)?
        .ok_or_else(|| Code::NotFound.err("initialize the library first"))?;
    checked(ctx.env, &state.repo)?;
    Ok(state)
}

/// Effects, summary and details of trusting a repository, `first` with what it is trusted for.
fn remote_review(plan: &RemotePlan, first: String) -> (Effects, Vec<String>, Vec<String>) {
    let mut effects = Effects::none();
    effects.push(
        EffectKind::RemoteChange,
        None,
        "以后知识库的改动会推送到这个仓库，也从它取回",
    );
    let mut summary = vec![first];
    if let Some(why) = plan.needs_privacy_attestation() {
        summary.push(format!("没法自动核实这个仓库是不是私有的：{why}。"));
        summary.push("你自己核实过它是你的私有仓，才点确认。".into());
    }
    let details = vec![
        format!("知识库编号 {}", plan.repo_id()),
        format!("仓库现在的提交 {}", plan.binding().target_version),
    ];
    (effects, summary, details)
}

fn save_remote(ctx: &Ctx, repo_id: &str, url: &str) -> Result<()> {
    let path = remote_dir(ctx.env, url)?;
    if path.is_none() && local_remote_path(url).is_some() {
        return Err(Code::NotFound.err("remote disappeared"));
    }
    RemoteState {
        repo_id: repo_id.into(),
        url: url.into(),
        path,
    }
    .save(ctx.env)
}

fn join_lock(ctx: &Ctx) -> Result<TxLock> {
    ctx.caller.cancel().check()?;
    let lock = ctx.env.lock_with_round()?;
    recover(ctx.env, &lock)?;
    if RepoState::load(ctx.env)?.is_some() {
        return Err(Code::AlreadyExists.err("this device already has a library"));
    }
    Ok(lock)
}

pub(super) fn join(ctx: &Ctx, params: &Value) -> Result<Value> {
    let repo = expand_path(ctx.env, text(params, "repo").unwrap_or_default())?;
    checked(ctx.env, &repo)?;
    let device = text(params, "device").unwrap_or_default();
    let url = text(params, "remote").unwrap_or_default();
    let s = staging(ctx.env);
    let lock = join_lock(ctx)?;
    s.init(&lock)?;
    if s.worktree_head(&repo)?.is_none() {
        check_target(&repo)?;
    }
    let configured = s.remote()?;
    if configured.as_deref().is_some_and(|old| old != url) {
        return Err(Code::Blocked.err("resume with the same join remote"));
    }
    let mut first = false;
    let (lock, repo_id) = if configured.is_some() {
        let id = s.approved_repo(&lock, url)?;
        (lock, id)
    } else {
        if s.head()?.is_some() {
            return Err(Code::Blocked.err("resume initialization before changing repositories"));
        }
        let plan = s.preview_remote(&lock, url)?;
        let (effects, summary, details) = remote_review(
            &plan,
            format!("用 {url} 作为这台电脑的私有仓，从它取回知识库"),
        );
        drop(lock);
        let proof = authorize_with(
            Confirm::Always,
            ctx.caller,
            plan.binding(),
            &effects,
            &summary,
            &details,
        )?
        .ok_or_else(missing)?;
        let lock = join_lock(ctx)?;
        s.approve_remote(&lock, &plan, &proof)?;
        first = true;
        (lock, plan.repo_id().to_owned())
    };
    let record = RepoState {
        repo,
        repo_id,
        device: device.into(),
    };
    let s = trusted_staging(ctx.env, &record);
    let drafts = Drafts::new();
    let check = |r: &crate::v2::git::publish::RecipientReview<'_>| review_join(&s, r);
    let incoming = s.fetch_incoming(&lock, &drafts, &check)?.for_device(device);
    let binding = incoming.join_binding(&record.repo)?;
    let files = s.files(incoming.remote())?;
    let mut effects = Effects::none();
    effects.push(
        EffectKind::LayoutChange,
        None,
        "第一次把知识库放到这台电脑上，不改 agent 的配置",
    );
    let summary = [
        format!(
            "把知识库取到 {}，这台电脑叫「{device}」",
            record.repo.display()
        ),
        format!(
            "来自 {url}，共 {} 个文件，其中 {} 个可执行，都通过了检查",
            files.len(),
            files.values().filter(|e| **e).count()
        ),
        "不会批准设备，也不会放行密钥".to_owned(),
    ];
    let (effects, mut summary) = super::readable(ctx.env.home(), &effects, &summary);
    let mut details = vec![
        format!("知识库编号 {}", record.repo_id),
        format!("仓库现在的提交 {}", incoming.remote()),
    ];
    if !incoming.slips().is_empty() {
        summary.push(format!(
            "这个仓库的历史里有 {} 处写坏过，最新的一版已经是对的，会跳过它们：",
            incoming.slips().len()
        ));
        slipped(incoming.slips(), &mut summary, &mut details);
    }
    let enrollment = files.contains_key("secrets/recipients.toml");
    if enrollment {
        summary.push(ENROLL.into());
    }
    drop(lock);
    let proof = match authorize_with(
        Confirm::Always,
        ctx.caller,
        &binding,
        &effects,
        &summary,
        &details,
    ) {
        // The App's first click is bound only to the remote. Present the
        // next review without using that click to authorize the checkout.
        Err(e) if first && Code::ConfirmationStale.is(&e) => {
            // Built and display-safe like every confirmation request (recheck F1), so one
            // dialog shows both.
            let request = confirm::request(&binding, &effects, &summary, &details)?;
            return Err(Code::NeedsLocalConfirmation
                .err("远端已批准，请在本机核对首次检出")
                .details(super::sanitize(request.fields())));
        }
        other => other?.ok_or_else(missing)?,
    };
    let lock = join_lock(ctx)?;
    crate::v2::contract::cancel::uncancellable(|| {
        s.join_past(&lock, &record.repo, &incoming, &proof)?;
        let commit = s.integrate(&lock, &incoming, &drafts, &BTreeMap::new(), None, &check)?;
        s.finish_join(&lock, &record.repo, &incoming, &proof)?;
        save_remote(ctx, &record.repo_id, url)?;
        record.save(ctx.env)?;
        let mut result = serde_json::to_value(Init {
            repo_id: record.repo_id,
            repo: record.repo,
            staging: s.dir().to_owned(),
            commit,
        })?;
        if enrollment {
            result["enrollment"] = enrollment_steps();
            result["next"] = result["enrollment"]["next"].clone();
        }
        Ok(result)
    })
}

fn missing() -> crate::Error {
    Code::NeedsLocalConfirmation.err("review this operation locally")
}

pub(super) fn remote_prepare(ctx: &Ctx, params: &Value) -> Result<Prepared> {
    let record = state(ctx)?;
    let s = trusted_staging(ctx.env, &record);
    let url = text(params, "remote").unwrap_or_default();
    let plan = locked(ctx, |lock| s.preview_remote(lock, url))?;
    if plan.binding().method != "repo.remote" {
        return Err(Code::Blocked.err("complete join first"));
    }
    let (effects, summary, details) = remote_review(&plan, format!("把知识库的私有仓换成 {url}"));
    Ok(Prepared {
        binding: plan.binding().clone(),
        effects,
        summary,
        details,
        state: Box::new((url.to_owned(), plan)),
    })
}

pub(super) fn remote_commit(
    ctx: &Ctx,
    tx: Tx,
    p: Prepared,
    proof: Option<Confirmation>,
) -> Result<Value> {
    let (url, plan): (String, RemotePlan) = downcast(p)?;
    let record = state(ctx)?;
    let s = trusted_staging(ctx.env, &record);
    s.approve_remote(&tx.lock, &plan, &proof.ok_or_else(missing)?)?;
    save_remote(ctx, &record.repo_id, &url)?;
    Ok(json!({"repo_id":record.repo_id,"remote":url}))
}

pub(super) fn backup_prepare(ctx: &Ctx, params: &Value) -> Result<Prepared> {
    let record = state(ctx)?;
    let s = trusted_staging(ctx.env, &record);
    let oid = text(params, "commit").unwrap_or_default();
    let (backup, binding) = locked(ctx, |lock| s.backup_removal(lock, &record.repo, oid))?;
    let mut effects = Effects::none();
    effects.push(EffectKind::Deletion, None, "删除统一文件名时留下的备份");
    Ok(Prepared {
        binding,
        effects,
        summary: vec![
            format!("删除统一文件名时留下的备份 {}", backup.display()),
            "正在用的知识库、私有仓和历史都不动".into(),
        ],
        details: vec![format!("备份对应的提交 {oid}")],
        state: Box::new(oid.to_owned()),
    })
}

pub(super) fn backup_commit(
    ctx: &Ctx,
    tx: Tx,
    p: Prepared,
    proof: Option<Confirmation>,
) -> Result<Value> {
    let oid: String = downcast(p)?;
    let record = state(ctx)?;
    let s = trusted_staging(ctx.env, &record);
    s.remove_path_backup(&tx.lock, &record.repo, &oid, &proof.ok_or_else(missing)?)?;
    Ok(json!({"removed":oid}))
}

/// Neither repair may move `main` away from a publication that the next round has to settle.
fn unsettled(ctx: &Ctx, s: &Staging) -> Result<()> {
    match s.head()? {
        Some(head) => crate::v2::secrets::publish::settled(ctx.env, &head),
        None => Ok(()),
    }
}

/// The repairs of what an interrupted publication left (`secrets::publish`).
fn repair_publication(ctx: &Ctx, action: Option<&str>) -> Result<Option<Prepared>> {
    let again = match action {
        Some("rebuild_record") => {
            let plan = locked(ctx, |lock| NewRecord::plan(ctx.env, lock))?;
            return Ok(Some(Prepared {
                binding: plan.binding.clone(),
                effects: plan.effects.clone(),
                summary: plan.summary.clone(),
                details: plan.details.clone(),
                state: Box::new(plan),
            }));
        }
        Some("give_up") => false,
        Some("publish_again") => true,
        _ => return Ok(None),
    };
    let plan = locked(ctx, |lock| Vault::open(ctx.env)?.give_up_plan(lock, again))?;
    Ok(Some(Prepared {
        binding: plan.binding.clone(),
        effects: plan.effects.clone(),
        summary: plan.summary.clone(),
        details: plan.details.clone(),
        state: Box::new(plan),
    }))
}

/// How many old mistakes the dialog spells out. It says how many there are, and every commit is
/// in the details.
const SPELLED_OUT: usize = 12;

fn slipped(rows: &[Row], summary: &mut Vec<String>, details: &mut Vec<String>) {
    summary.extend(rows.iter().take(SPELLED_OUT).map(|row| row.words.clone()));
    if rows.len() > SPELLED_OUT {
        summary.push(format!("另外 {} 处在详细里", rows.len() - SPELLED_OUT));
        details.extend(rows[SPELLED_OUT..].iter().map(|row| row.words.clone()));
    }
    details.extend(rows.iter().map(|row| {
        let path = row.path.as_deref().unwrap_or("（名字不便显示）");
        format!("{path}　提交 {}", row.made.commit)
    }));
}

pub(super) fn repair_prepare(ctx: &Ctx, params: &Value) -> Result<Prepared> {
    let record = state(ctx)?;
    if let Some(prepared) = repair_publication(ctx, text(params, "action"))? {
        return Ok(prepared);
    }
    let s = trusted_staging(ctx.env, &record);
    unsettled(ctx, &s)?;
    if text(params, "action") == Some("normalize_paths") {
        let plan = locked(ctx, |lock| {
            s.path_repair_plan(lock, &record.repo, &record.repo_id)
        })?;
        let mut summary = vec![format!(
            "把 {} 个文件名改成统一的存法，内容和可执行标记不变，另存一个新提交，不改写历史",
            plan.names.len()
        )];
        if plan.current {
            summary.push(format!(
                "这台电脑上的知识库会换成改好的版本，原来的整份留在 {}",
                plan.backup.display()
            ));
        }
        summary.extend(plan.names.iter().map(|(_, b)| b.clone()));
        // The two spellings look the same: only the escapes tell them apart.
        let mut details = vec![format!("私有仓现在的提交 {}", plan.binding.target_version)];
        details.extend(
            plan.names
                .iter()
                .map(|(a, b)| format!("NFD → NFC　{} → {}", a.escape_debug(), b.escape_debug())),
        );
        return Ok(Prepared {
            binding: plan.binding.clone(),
            summary,
            details,
            effects: Effects::none(),
            state: Box::new(plan),
        });
    }
    if text(params, "action") == Some("skip_history") {
        let plan = locked(ctx, |lock| s.skip_plan(lock, &record.repo_id))?;
        let rows = &plan.slips.rows;
        let mut summary = vec![format!(
            "私有仓的历史里有 {} 处写坏过，最新的一版已经是对的。同步时跳过下面这些，别的照样检查：",
            rows.len()
        )];
        let mut details = vec![format!("私有仓现在的提交 {}", plan.tip)];
        slipped(rows, &mut summary, &mut details);
        summary.push(
            "只对这台电脑、这几处有效；以后有人改写仓库的历史，就作废重问。不改写历史，agent 正在用的内容不变".into(),
        );
        return Ok(Prepared {
            binding: plan.binding.clone(),
            effects: Effects::none(),
            summary,
            details,
            state: Box::new(plan),
        });
    }
    let action = match text(params, "action") {
        Some("abandon") => Repair::Abandon,
        Some("resume_import") => Repair::ResumeImport,
        _ => Repair::ReviewMain,
    };
    let plan = locked(ctx, |lock| {
        s.preview_repair(lock, &record.repo, &record.repo_id, action)
    })?;
    let summary = vec![
        match action {
            Repair::Abandon => "放弃这台电脑上没推送、也没生效的提交，回到正在用的版本",
            Repair::ResumeImport => "退回到上次导入存下的提交，好把那次导入接着做完",
            Repair::ReviewMain => "检查本机知识库里来路不明的提交，通过后当成正常改动收下",
        }
        .into(),
        "只动这台电脑上的知识库历史，换下来的历史会另外留着；agent 正在用的内容不变".into(),
    ];
    let details = vec![
        format!("原来的提交 {}", plan.binding().before),
        format!("之后的提交 {}", plan.target()),
    ];
    Ok(Prepared {
        binding: plan.binding().clone(),
        effects: Effects::none(),
        summary,
        details,
        state: Box::new(plan),
    })
}

pub(super) fn repair_commit(
    ctx: &Ctx,
    tx: Tx,
    p: Prepared,
    proof: Option<Confirmation>,
) -> Result<Value> {
    if p.state.is::<PathRepair>() {
        let plan: PathRepair = downcast(p)?;
        let s = trusted_staging(ctx.env, &state(ctx)?);
        let commit = s.normalize_paths(&tx.lock, &plan, &proof.ok_or_else(missing)?)?;
        return Ok(
            json!({"commit":commit,"active_changed":plan.current,"backup":plan.current.then_some(plan.backup),"normalized":plan.names.len(),"next":"sync.run"}),
        );
    }
    if p.state.is::<SkipPlan>() {
        let record = state(ctx)?;
        let s = trusted_staging(ctx.env, &record);
        let plan = s.skip_history(&tx.lock, &record.repo_id, &proof.ok_or_else(missing)?)?;
        return Ok(
            json!({"commit":plan.tip,"skipped":plan.slips.rows.len(),"active_changed":false,"next":"sync.run"}),
        );
    }
    if p.state.is::<NewRecord>() {
        return NewRecord::write(ctx.env, &tx.lock, &proof.ok_or_else(missing)?);
    }
    if p.state.is::<GiveUp>() {
        let plan: GiveUp = downcast(p)?;
        let proof = proof.ok_or_else(missing)?;
        return Vault::open(ctx.env)?.give_up(&tx.lock, &plan, &proof);
    }
    let plan: RepairPlan = downcast(p)?;
    let s = trusted_staging(ctx.env, &state(ctx)?);
    let commit = s.repair(&tx.lock, &plan, &proof.ok_or_else(missing)?)?;
    if let Some(expected) = plan.abandoned_record() {
        let path = ctx.env.paths().import_state().join("pending.toml");
        checked(ctx.env, &path)?;
        let evidence = super::state::read_state(ctx.env, &path)?;
        if evidence
            .as_deref()
            .map(|v| sha256_hex(v.as_bytes()))
            .as_deref()
            != Some(expected)
        {
            return Err(Code::ExternalChange.err("pending import changed"));
        }
        PendingImport::clear(ctx.env)?;
    }
    Ok(json!({"commit":commit,"active_changed":false}))
}

fn replacement(s: &Staging, lock: &TxLock, params: &Value) -> Result<RepoChangeset> {
    let base = s
        .trusted_base(lock)?
        .ok_or_else(|| Code::Blocked.err("no trusted remote baseline"))?;
    let head = s
        .head()?
        .ok_or_else(|| Code::NotFound.err("no local history"))?;
    let mut plan = RepoChangeset {
        parent: Some(base.clone()),
        message: "sync: rebuild reviewed paths from trusted base".into(),
        changes: vec![],
    };
    if let Some(paths) = params["paths"].as_array() {
        let before = s.approved_entries(&base)?;
        let files = s.files(&head)?;
        for item in paths {
            let path = item.as_str().unwrap_or_default();
            if !safe_relative(path) || path.starts_with("secrets/") || path.ends_with(".age") {
                return Err(
                    Code::InvalidParams.err("only portable non-secret paths can be restored")
                );
            }
            let executable = *files
                .get(path)
                .ok_or_else(|| Code::NotFound.err("selected file is absent"))?;
            let content = s
                .show(&head, path)?
                .ok_or_else(|| Code::NotFound.err("selected blob is absent"))?;
            plan.changes.push(RepoFileChange {
                path: path.into(),
                before: before.get(path).cloned(),
                after: Some(RepoBlob {
                    content,
                    executable,
                }),
            });
        }
    }
    Ok(plan)
}

pub(super) fn rebuild_prepare(ctx: &Ctx, params: &Value) -> Result<Prepared> {
    let s = trusted_staging(ctx.env, &state(ctx)?);
    unsettled(ctx, &s)?;
    let (plan, binding) = locked(ctx, |lock| {
        let plan = replacement(&s, lock, params)?;
        let binding = s.rebuild_binding(lock, &plan)?;
        Ok((plan, binding))
    })?;
    let mut summary = vec![
        "把本机没推送的历史另外留着，再从私有仓重建知识库的历史".to_owned(),
        match plan.changes.len() {
            0 => "本机没推送的改动都不带回".into(),
            n => format!("只带回下面 {n} 个文件，本机其余没推送的改动不带回"),
        },
    ];
    let mut details = vec![
        format!("本机的提交 {}", binding.before),
        format!("私有仓的提交 {}", binding.target_version),
    ];
    for c in &plan.changes {
        if let Some(blob) = &c.after {
            let mark = if blob.executable {
                "（可执行）"
            } else {
                ""
            };
            summary.push(format!("{}{mark}", c.path));
            details.push(format!("{} 的内容摘要 {}", c.path, blob.entry().sha256));
        }
    }
    summary.push("不会推送，agent 正在用的内容也不变".into());
    Ok(Prepared {
        binding,
        effects: Effects::none(),
        summary,
        details,
        state: Box::new(plan),
    })
}

pub(super) fn rebuild_commit(
    ctx: &Ctx,
    tx: Tx,
    p: Prepared,
    proof: Option<Confirmation>,
) -> Result<Value> {
    let old = p.binding.before.clone();
    let plan: RepoChangeset = downcast(p)?;
    let s = trusted_staging(ctx.env, &state(ctx)?);
    let commit = s.rebuild(&tx.lock, &plan, &proof.ok_or_else(missing)?)?;
    Ok(
        json!({"commit":commit,"quarantine":format!("refs/continuo/quarantine/{old}"),"active_changed":false}),
    )
}

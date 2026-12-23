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
            api::Init, authorize, sha256_hex, Code, Confirm, Confirmation, EffectKind, Effects,
            RepoBlob, RepoChangeset, RepoFileChange, TxLock,
        },
        git::{
            control::safe_relative,
            publish::{
                local_remote_path, Drafts, PathRepair, RemotePlan, Repair, RepairPlan, Staging,
            },
        },
        secrets::publish::{enrollment_steps, review_join, ENROLL},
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

fn remote_review(plan: &RemotePlan, url: &str) -> (Effects, Vec<String>) {
    let mut effects = Effects::none();
    effects.push(EffectKind::RemoteChange, None, "核对私有仓库和库身份");
    let mut summary = vec![
        format!("远端 {url}"),
        format!(
            "库 ID {}，提交 {}",
            plan.repo_id(),
            plan.binding().target_version
        ),
    ];
    if plan.needs_privacy_attestation() {
        summary.push("无法自动核实可见性。仅在你已核实这是自己的私有仓库时批准。".into());
    }
    (effects, summary)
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
        let (effects, summary) = remote_review(&plan, url);
        drop(lock);
        let proof = authorize(
            Confirm::Always,
            ctx.caller,
            plan.binding(),
            &effects,
            &summary,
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
        "建立首次活跃检出，不写入原生配置",
    );
    let mut summary = vec![
        format!(
            "库 {}，远端 {url}，提交 {}",
            record.repo_id,
            incoming.remote()
        ),
        format!("设备 {device}，检出至 {}", record.repo.display()),
        format!(
            "已验证 {} 个文件，其中 {} 个有执行位。不会批准设备或放行密钥。",
            files.len(),
            files.values().filter(|e| **e).count()
        ),
    ];
    let enrollment = files.contains_key("secrets/recipients.toml");
    if enrollment {
        summary.push(ENROLL.into());
    }
    drop(lock);
    let proof = match authorize(Confirm::Always, ctx.caller, &binding, &effects, &summary) {
        // The App's first click is bound only to the remote. Present the
        // next review without using that click to authorize the checkout.
        Err(e) if first && Code::ConfirmationStale.is(&e) => {
            // Display-safe like every confirmation request (recheck F1): the remote URL and
            // path are the caller's text.
            let summary: Vec<String> = summary
                .iter()
                .map(|line| crate::v2::contract::display_safe(line))
                .collect();
            // The same fields as the first review, so one dialog shows both.
            let digest = binding.digest()?;
            let details = json!({
                "method": "repo.join",
                "code": crate::v2::contract::confirm::short_code(&digest),
                "assurance": effects.assurance(),
                "binding": digest,
                "summary": summary,
                "effects": effects,
            });
            return Err(Code::NeedsLocalConfirmation
                .err("远端已批准，请在本机核对首次检出")
                .details(super::sanitize(details)));
        }
        other => other?.ok_or_else(missing)?,
    };
    let lock = join_lock(ctx)?;
    crate::v2::contract::cancel::uncancellable(|| {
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
    let (effects, summary) = remote_review(&plan, url);
    Ok(Prepared {
        binding: plan.binding().clone(),
        effects,
        summary,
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
    effects.push(EffectKind::Deletion, None, "删除本机路径修复备份");
    Ok(Prepared {
        binding,
        effects,
        summary: vec![format!(
            "删除旧工作树 {}（提交 {oid}），保留隔离引用、活跃工作树及远端历史",
            backup.display()
        )],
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

pub(super) fn repair_prepare(ctx: &Ctx, params: &Value) -> Result<Prepared> {
    let record = state(ctx)?;
    let s = trusted_staging(ctx.env, &record);
    if text(params, "action") == Some("normalize_paths") {
        let plan = locked(ctx, |lock| {
            s.path_repair_plan(lock, &record.repo, &record.repo_id)
        })?;
        let mut summary = vec![format!(
            "核对远端 {}，保留两种拼法的全部内容和执行位，以后继提交修复路径，不改写历史",
            plan.binding.target_version
        )];
        if plan.current {
            summary.push(format!(
                "本机已检出旧路径。复核后将旧工作树完整保留在 {}，在原位检出更正提交",
                plan.backup.display()
            ));
        }
        summary.extend(
            plan.names
                .iter()
                .map(|(a, b)| format!("NFD → NFC　{} → {}", a.escape_debug(), b.escape_debug())),
        );
        return Ok(Prepared {
            binding: plan.binding.clone(),
            summary,
            effects: Effects::none(),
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
        format!(
            "修复隔离区 {action:?}，从 {} 到 {}",
            plan.binding().before,
            plan.target()
        ),
        "仅调整本机隔离区。被替换的历史将保留在隔离引用中，不切换活跃树。".into(),
    ];
    Ok(Prepared {
        binding: plan.binding().clone(),
        effects: Effects::none(),
        summary,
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
    let (plan, binding) = locked(ctx, |lock| {
        let plan = replacement(&s, lock, params)?;
        let binding = s.rebuild_binding(lock, &plan)?;
        Ok((plan, binding))
    })?;
    let mut summary = vec![format!(
        "先隔离本机提交 {}，从可信远端 {} 重建。只带回下列 {} 个文件，不推送或切换活跃树。",
        binding.before,
        binding.target_version,
        plan.changes.len()
    )];
    for c in &plan.changes {
        if let Some(blob) = &c.after {
            summary.push(format!(
                "{}，摘要 {}，可执行 {}",
                c.path,
                blob.entry().sha256,
                blob.executable
            ));
        }
    }
    Ok(Prepared {
        binding,
        effects: Effects::none(),
        summary,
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

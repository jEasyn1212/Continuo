//! B7's source bytes and private inputs stay in the host. The service carries
//! only a selection and digest across the local confirmation boundary.
use super::{
    import_ops::{check_scope, instances_at},
    repo_ops::{approved_remote, downcast, text},
    state::{active, check_commit_identity, checked, expand_path, trusted_staging, PendingImport},
    Ctx, Prepared, Tx,
};
use crate::{
    v2::{
        adapter::{self, host::AdapterHost},
        contract::{digest_json, Code, Confirmation, TxLock},
        import::batch::{Batch, Preview, Selection, Source},
        secrets::publish::Vault,
        writer::Writer,
    },
    Result,
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

fn invalid() -> crate::Error {
    Code::InvalidParams.err("invalid batch selection or source")
}

fn with_batch<T>(
    ctx: &Ctx,
    params: &Value,
    f: impl FnOnce(&Batch<'_>, &Selection, &str, &str) -> Result<T>,
) -> Result<T> {
    let env = ctx.env;
    let active = active(env)?;
    let record = &active.state;
    if PendingImport::load(env, record)?.is_some() {
        return Err(Code::Blocked.err("finish the pending single-source import first"));
    }
    let s = trusted_staging(env, record);
    let head = s.head()?.ok_or_else(invalid)?;
    let live = s.worktree_head(&record.repo)?.ok_or_else(invalid)?;
    check_commit_identity(&s, &head, record)?;
    check_commit_identity(&s, &live, record)?;
    // C2 may already have created the recovery envelope in staging. Never
    // substitute a newer, unreviewed set or skill for the user's active copy.
    if head != live
        && (!s.ancestor(&live, &head)?
            || s.changed(&live, &head)?
                .iter()
                .any(|p| !p.starts_with("secrets/")))
    {
        return Err(Code::Blocked.err("review the active library before importing"));
    }
    let entries = s.approved_entries(&live)?;
    let view = active.library.reviewed(&entries)?;
    let mut sources = vec![];
    let mut selected = BTreeSet::new();
    for source in params["sources"].as_array().ok_or_else(invalid)? {
        let root = expand_path(env, text(source, "root").ok_or_else(invalid)?)?;
        checked(env, &root)?;
        let agent = text(source, "agent").ok_or_else(invalid)?;
        let adapter = adapter::builtin(agent)?;
        let profile = text(source, "native_profile");
        let instance = instances_at(env, adapter.as_ref(), &root)?
            .into_iter()
            .find(|i| i.native_profile.as_deref() == profile)
            .ok_or_else(|| {
                Code::NotFound.err("no matching native instance at the selected root")
            })?;
        if !selected.insert((agent, root, profile)) {
            return Err(invalid());
        }
        for scope in adapter.scope(&instance)?.read {
            check_scope(env, &scope)?;
        }
        sources.push(Source {
            instance,
            persona: text(source, "persona").map(str::to_owned),
        });
    }
    let choices: Selection = match params.get("choices") {
        Some(v) => serde_json::from_value(v.clone()).map_err(|_| invalid())?,
        None => Selection::new(),
    };
    let remote = s.remote()?;
    if let Some(url) = &remote {
        approved_remote(ctx, record, url)?;
    }
    let context = digest_json(&(Vault::open(env)?.import_context()?, &live))?;
    let host = AdapterHost::new(env.home());
    let ownership = Writer::new(env.paths()).ownership()?;
    let batch = Batch {
        host: &host,
        library: &view,
        parent: &head,
        sources: &sources,
        ownership: &ownership,
        // No implicit external path grants or vendor provenance from RPC.
        trusted: &[],
        vendors: &BTreeMap::new(),
        capacity: u64::MAX,
        guard: env.guard(),
    };
    f(&batch, &choices, &context, &live)
}

fn inspect(ctx: &Ctx, params: &Value) -> Result<Preview> {
    with_batch(ctx, params, |batch, choices, binding, _| {
        batch.preview_for(choices, binding)
    })
}
pub(super) fn preview(ctx: &Ctx, params: &Value) -> Result<Value> {
    Ok(serde_json::to_value(inspect(ctx, params)?)?)
}

pub(super) fn prepare(ctx: &Ctx, params: &Value) -> Result<Prepared> {
    let p = inspect(ctx, params)?;
    if text(params, "preview") != Some(p.digest.as_str()) {
        return Err(Code::PlanChanged.err("batch changed, preview the selection again"));
    }
    if p.choices.is_empty() {
        return Err(invalid());
    }
    let remote = super::state::staging(ctx.env)
        .remote()?
        .ok_or_else(|| Code::Blocked.err("approve a remote before publishing a batch"))?;
    let mut summary = vec![format!(
        "向已批准的远端 {remote} 发布 {} 项，原生文件不变",
        p.choices.len()
    )];
    for row in p.items.iter().filter(|r| p.choices.contains_key(&r.key)) {
        let choice = &p.choices[&row.key];
        let mode = if choice.encrypt {
            "整项加密"
        } else {
            "保留普通内容"
        };
        summary.push(format!(
            "{} → {} / {}，{mode}，摘要 {}",
            row.id, choice.set, choice.id, row.sha256
        ));
        for source in &row.sources {
            summary.push(format!(
                "{}，来源 {}",
                source.agent,
                source.source.path.display()
            ));
        }
        for field in &row.secrets {
            summary.push(format!(
                "{} → {:?}",
                field.field, choice.secrets[&field.key]
            ));
        }
        summary.extend(row.warnings.iter().cloned());
    }
    Ok(Prepared {
        binding: p.binding,
        effects: p.effects,
        summary,
        state: Box::new(params.clone()),
    })
}

pub(super) fn commit(
    ctx: &Ctx,
    tx: Tx,
    prepared: Prepared,
    proof: Option<Confirmation>,
) -> Result<Value> {
    let params: Value = downcast(prepared)?;
    let proof =
        proof.ok_or_else(|| Code::NeedsLocalConfirmation.err("review this batch locally"))?;
    with_batch(ctx, &params, |batch, choices, context, live| {
        let mut commit = None;
        let outcome = batch.store_for(
            &tx.lock,
            choices,
            &proof,
            Some(context),
            |change, private| {
                commit = Some(Vault::open(ctx.env)?.publish_import(&tx.lock, change, private)?);
                Ok(())
            },
        )?;
        if let Some(oid) = &commit {
            finish(ctx, &tx.lock, live, oid)?;
        }
        Ok(json!({"commit":commit,"published":outcome.published,"incomplete":outcome.incomplete}))
    })
}

fn finish(ctx: &Ctx, lock: &TxLock, live: &str, oid: &str) -> Result<()> {
    let record = super::state::RepoState::load(ctx.env)?.ok_or_else(invalid)?;
    let s = trusted_staging(ctx.env, &record);
    if s.head()?.as_deref() != Some(oid) || s.worktree_head(&record.repo)?.as_deref() != Some(live)
    {
        return Err(Code::ExternalChange
            .err("批次已发布，本机检出已改变，请核对")
            .details(json!({"published":true,"commit":oid})));
    }
    s.checkout(lock, &record.repo, oid).map_err(|e| {
        Code::ExternalChange
            .err("批次已发布，本机检出未完成，请核对原文件")
            .details(json!({"published":true,"commit":oid,"checkout_error":e.code}))
    })
}

//! Handler registry (服务注册表). A0 registered the two catalog-only system operations, A6 the
//! batch-1 handlers (sibling files `repo_ops`, `import_ops`, `native_ops`); afterwards only the
//! integrator edits this table. Anything not listed answers `not_implemented` without side effects.
//! D1 registered the batch-2 handlers: B1 `compose.preview`, B2 `layout.*`, B8 `local.status` and
//! `local.reclaim`, and C2's secret and device operations. C3's `secret.grant` stays unregistered
//! until C4 freezes executable changes in the active tree (docs/m1-interfaces.md §6, N1).
use super::{
    batch_ops, drift_ops, import_ops, library_ops, native_ops, repo_ops, sync_ops, targets, Ctx,
    Prepared, Service, ServiceEnv, Tx,
};
use crate::{
    v2::{
        adapter::host::AdapterHost,
        contract::{
            api::{Describe, OperationView, Version, API_VERSION},
            Confirmation,
        },
        secrets::{grants, publish},
    },
    Result,
};
use serde_json::Value;
use std::{collections::BTreeMap, rc::Rc};

pub enum Handler {
    /// Isolated fetch, local remote approval, then a separate checked-out tree approval.
    Join,
    /// No persistent side effects at all (no files, locks, Git or network writes).
    Read(fn(&Ctx, &Value) -> Result<Value>),
    /// `prepare` must be free of side effects and compute the real plan, including the
    /// effects it derives from the final diff. The service runs it twice: before `authorize`
    /// and again under the lock after recovery, and refuses when the two differ. `commit`
    /// receives the second result and the held lock, and must not take the lock again.
    Mutate {
        prepare: fn(&Ctx, &Value) -> Result<Prepared>,
        commit: fn(&Ctx, Tx, Prepared, Option<Confirmation>) -> Result<Value>,
    },
}

pub(super) fn handler(method: &str) -> Option<Handler> {
    Some(match method {
        "system.describe" => Handler::Read(describe),
        "system.version" => Handler::Read(version),
        "repo.init" => Handler::Mutate {
            prepare: repo_ops::init_prepare,
            commit: repo_ops::init_commit,
        },
        "repo.join" => Handler::Join,
        "repo.remote" => Handler::Mutate {
            prepare: sync_ops::remote_prepare,
            commit: sync_ops::remote_commit,
        },
        "sync.repair" => Handler::Mutate {
            prepare: sync_ops::repair_prepare,
            commit: sync_ops::repair_commit,
        },
        "sync.rebuild" => Handler::Mutate {
            prepare: sync_ops::rebuild_prepare,
            commit: sync_ops::rebuild_commit,
        },
        "local.scan" => Handler::Read(import_ops::scan),
        "import.batch_preview" => Handler::Read(batch_ops::preview),
        "import.batch_commit" => Handler::Mutate {
            prepare: batch_ops::prepare,
            commit: batch_ops::commit,
        },
        "import.preview" => Handler::Read(import_ops::preview),
        "import.commit" => Handler::Mutate {
            prepare: import_ops::commit_prepare,
            commit: import_ops::commit_commit,
        },
        "local.plan" => Handler::Read(native_ops::plan),
        "local.apply" => Handler::Mutate {
            prepare: native_ops::apply_prepare,
            commit: native_ops::apply_commit,
        },
        "local.rollback" => Handler::Mutate {
            prepare: native_ops::rollback_prepare,
            commit: native_ops::rollback_commit,
        },
        "sync.run" => Handler::Mutate {
            prepare: repo_ops::sync_prepare,
            commit: repo_ops::sync_commit,
        },
        "compose.preview" => Handler::Read(library_ops::compose_preview),
        "layout.list" => Handler::Read(library_ops::layout_list),
        "layout.preview_switch" => Handler::Read(library_ops::preview_switch),
        "layout.select" => Handler::Mutate {
            prepare: library_ops::select_prepare,
            commit: library_ops::select_commit,
        },
        "local.status" => Handler::Read(drift_ops::status),
        "local.reclaim" => Handler::Mutate {
            prepare: drift_ops::reclaim_prepare,
            commit: drift_ops::reclaim_commit,
        },
        other => return publish::handler(other),
    })
}

/// Run `call` with the trusted adapter host C3 resolves secret destinations with: the built-in
/// adapters and the version probed for every target of the approved layout on this machine.
/// Only `local.rollback` reads grants today (`grants::rollback_plan`); `secret.grant` joins it
/// once registered. The host never comes from request parameters or the synced repository.
/// Native variable names and `programs` have no local configuration yet, so both stay empty and
/// such a secret stays pending (C3 README).
pub(super) fn with_grant_host<T>(env: &ServiceEnv, method: &str, call: impl FnOnce() -> T) -> T {
    if method != "local.rollback" {
        return call();
    }
    let mut host = grants::Host::new(AdapterHost::new(env.home()));
    host.versions = probed_versions(env).unwrap_or_default();
    grants::with_host(Rc::new(host), call)
}

fn probed_versions(env: &ServiceEnv) -> Result<BTreeMap<String, String>> {
    let approved = targets::Approved::load(env)?;
    let view = approved.view()?;
    let expansion = approved.expansion(env, &view)?;
    let (resolved, _) = targets::resolve_all(env, &approved, &view, &expansion);
    Ok(resolved
        .into_iter()
        .filter_map(|r| r.instance.version.map(|v| (r.target.id, v)))
        .collect())
}

fn describe(ctx: &Ctx, _: &Value) -> Result<Value> {
    let operations = Service::available(ctx.caller)
        .into_iter()
        .map(|o| OperationView {
            method: o.method.into(),
            tool: o.tool(),
            description: o.description.into(),
            owner: o.owner.into(),
            write: o.access.write,
            network: o.access.network,
            admin: o.access.admin,
            confirm: serde_json::to_value(o.confirm)
                .ok()
                .and_then(|v| v.as_str().map(str::to_owned))
                .unwrap_or_default(),
            implemented: handler(o.method).is_some(),
            input_schema: o.input_schema.clone(),
        })
        .collect();
    Ok(serde_json::to_value(Describe {
        api_version: API_VERSION.into(),
        operations,
    })?)
}

fn version(_: &Ctx, _: &Value) -> Result<Value> {
    Ok(serde_json::to_value(Version {
        version: env!("CARGO_PKG_VERSION").into(),
        api_version: API_VERSION.into(),
        format: 1,
    })?)
}

//! Handler registry (服务注册表). A0 registers the two catalog-only system operations; A6 registers
//! the batch-1 handlers here (and may add sibling files under `service/`); afterwards only the
//! integrator edits this table. Anything not listed answers `not_implemented` without side effects.
use super::{Ctx, Prepared, Service, Tx};
use crate::{
    v2::contract::{
        api::{Describe, OperationView, Version, API_VERSION},
        Confirmation,
    },
    Result,
};
use serde_json::Value;

pub enum Handler {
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
        // A6: batch-1 handlers (see contract::catalog::BATCH_ONE).
        _ => return None,
    })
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

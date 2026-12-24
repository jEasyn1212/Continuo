//! The C3 grant hook D1 wires into `Hooks::granted`: `secrets::grants::inspect` under the
//! shared transaction lock. C4 asks before a connection that references a credential moves,
//! and again after every effective-version change (including removals and rollbacks), so C3
//! can observe the live routes.
use crate::{
    v2::{
        contract::TxLock,
        secrets::grants::{inspect, Status},
        service::ServiceEnv,
    },
    Result,
};

pub fn granted(
    env: &ServiceEnv,
    lock: &TxLock,
    target: &str,
    entry: &str,
    secret: &str,
) -> Result<bool> {
    Ok(inspect(env, lock, target, entry, secret)? == Status::Granted)
}

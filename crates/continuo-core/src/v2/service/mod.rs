//! `Service::call`: the single entry point for App, Web, CLI and MCP (A0, then A6 and D1).
//!
//! Fixed order, every step before any side effect of the next:
//! 1. method in the catalog, else `unknown_method`;
//! 2. caller policy covers the operation's access, else `permission_denied`;
//! 3. input ≤ 1 MiB; no parameter that tries to carry a confirmation; schema;
//! 4. `Confirm::Always` operations from callers that cannot confirm → `needs_local_confirmation`;
//! 5. no registered handler → `not_implemented`;
//! 6. read handlers run; mutating handlers `prepare` (no side effects), then `authorize` decides
//!    from the real plan, then `commit` runs with the confirmation proof.
mod handlers;

use super::contract::{
    authorize, catalog::Confirm, catalog::Operation, error::Code, is_id, is_sha256, operation,
    Caller, Confirmation, ConfirmationBinding, Effects, LegacyDirs, LocalPaths,
};
use crate::Result;
use serde_json::{json, Value};
use std::{
    any::Any,
    path::{Path, PathBuf},
};

pub use handlers::Handler;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HandlerKind {
    Read,
    Mutate,
}

const INPUT_LIMIT: usize = 1024 * 1024;

/// Paths the service works with. Construction never touches the file system and refuses
/// configuration roots that are, contain, or lie inside a 0.7 data directory.
#[derive(Debug, Clone)]
pub struct ServiceEnv {
    home: PathBuf,
    paths: LocalPaths,
    legacy: LegacyDirs,
}

impl ServiceEnv {
    /// Default layout: `<home>/.config/continuo`.
    pub fn new(home: PathBuf, legacy: LegacyDirs) -> Result<Self> {
        let paths = LocalPaths::for_home(&home);
        Self::with_paths(home, paths, legacy)
    }

    pub fn with_paths(home: PathBuf, paths: LocalPaths, legacy: LegacyDirs) -> Result<Self> {
        if !home.is_absolute() {
            return Err(Code::OutOfScope.err("home must be absolute"));
        }
        legacy.refuse(paths.config_dir())?;
        Ok(Self {
            home,
            paths,
            legacy,
        })
    }

    pub fn home(&self) -> &Path {
        &self.home
    }

    pub fn paths(&self) -> &LocalPaths {
        &self.paths
    }

    /// Every caller-supplied or configured path (repository, roots, staging) passes here first.
    pub fn check_path(&self, path: &Path) -> Result<()> {
        self.legacy.refuse(path)
    }
}

/// Per-call context handed to handlers.
pub struct Ctx<'a> {
    pub env: &'a ServiceEnv,
    pub caller: &'a Caller,
    pub op: &'static Operation,
}

/// Output of a mutating handler's side-effect-free first phase.
pub struct Prepared {
    /// What a confirmation would bind to.
    pub binding: ConfirmationBinding,
    /// Effects of the real plan; decide whether confirmation is needed.
    pub effects: Effects,
    /// Human-readable lines for the confirmation prompt.
    pub summary: Vec<String>,
    /// Handler-private plan carried to `commit` (downcast there).
    pub state: Box<dyn Any + Send>,
}

pub struct Service {
    env: ServiceEnv,
}

impl Service {
    /// Never touches the file system.
    pub fn new(env: ServiceEnv) -> Self {
        Self { env }
    }

    pub fn env(&self) -> &ServiceEnv {
        &self.env
    }

    /// True once a handler is registered for `method`.
    pub fn implemented(method: &str) -> bool {
        handlers::handler(method).is_some()
    }

    /// Kind of the registered handler, `None` when unregistered.
    pub fn handler_kind(method: &str) -> Option<HandlerKind> {
        handlers::handler(method).map(|h| match h {
            Handler::Read(_) => HandlerKind::Read,
            Handler::Mutate { .. } => HandlerKind::Mutate,
        })
    }

    /// Operations the caller's policy enables.
    pub fn available(caller: &Caller) -> Vec<&'static Operation> {
        super::contract::catalog()
            .iter()
            .filter(|o| permitted(o, caller))
            .collect()
    }

    pub fn call(&self, caller: &Caller, method: &str, params: Value) -> Result<Value> {
        let op = operation(method).ok_or_else(|| Code::UnknownMethod.err("unknown method"))?;
        if !permitted(op, caller) {
            return Err(Code::PermissionDenied
                .err("this interface does not enable the operation")
                .details(json!({"method": method, "access": op.access})));
        }
        if serde_json::to_vec(&params)?.len() > INPUT_LIMIT {
            return Err(Code::InputTooLarge.err("input exceeds 1 MiB"));
        }
        refuse_confirmation_params(&params)?;
        validate(&op.input_schema, &params)?;
        if op.confirm == Confirm::Always && !caller.can_confirm() {
            return Err(Code::NeedsLocalConfirmation
                .err("this operation is only available in the Continuo App or an interactive CLI")
                .details(json!({"method": method})));
        }
        let handler = handlers::handler(method)
            .ok_or_else(|| super::contract::not_implemented(method, op.owner))?;
        let ctx = Ctx {
            env: &self.env,
            caller,
            op,
        };
        match handler {
            Handler::Read(read) => read(&ctx, &params),
            Handler::Mutate { prepare, commit } => {
                let prepared = prepare(&ctx, &params)?;
                let confirmation: Option<Confirmation> = authorize(
                    op.confirm,
                    caller,
                    &prepared.binding,
                    &prepared.effects,
                    &prepared.summary,
                )?;
                commit(&ctx, prepared, confirmation)
            }
        }
    }
}

fn permitted(op: &Operation, caller: &Caller) -> bool {
    let policy = caller.policy();
    (!op.access.write || policy.write)
        && (!op.access.network || policy.network)
        && (!op.access.admin || policy.admin)
}

/// Wrap a result for any interface.
pub fn envelope(result: Result<Value>) -> Value {
    match result {
        Ok(data) => {
            json!({"api_version": super::contract::api::API_VERSION, "ok": true, "data": data})
        }
        Err(error) => {
            json!({"api_version": super::contract::api::API_VERSION, "ok": false, "error": error})
        }
    }
}

/// A local confirmation can never arrive as a parameter, at any depth.
fn refuse_confirmation_params(value: &Value) -> Result<()> {
    match value {
        Value::Object(map) => {
            for (key, inner) in map {
                let key = key.to_ascii_lowercase();
                if key.contains("confirm") || key.contains("approv") {
                    return Err(Code::InvalidParams
                        .err("local confirmation cannot be passed as a parameter")
                        .details(json!({"field": key})));
                }
                refuse_confirmation_params(inner)?;
            }
            Ok(())
        }
        Value::Array(items) => items.iter().try_for_each(refuse_confirmation_params),
        _ => Ok(()),
    }
}

/// Validator for the catalog's schema subset: object with `properties`, `required`,
/// `additionalProperties: false`; strings (`minLength`, `enum`, `format: id | sha256`),
/// integers (`minimum`, `maximum`), booleans, and arrays of strings
/// (`minItems`, `uniqueItems`, item `format`). Adapted from the 0.7 `api::validate`.
pub fn validate(schema: &Value, params: &Value) -> Result<()> {
    let invalid = |key: &str| {
        Code::InvalidParams
            .err(format!("invalid value for {key}"))
            .details(json!({"field": key}))
    };
    let object = params
        .as_object()
        .ok_or_else(|| Code::InvalidParams.err("parameters must be an object"))?;
    let properties = schema["properties"].as_object().expect("catalog schema");
    for required in schema["required"].as_array().expect("catalog schema") {
        let key = required.as_str().expect("catalog schema");
        if !object.contains_key(key) {
            return Err(Code::InvalidParams
                .err(format!("missing required field {key}"))
                .details(json!({"field": key})));
        }
    }
    for (key, value) in object {
        let spec = properties.get(key).ok_or_else(|| {
            Code::InvalidParams
                .err(format!("unknown field {key}"))
                .details(json!({"field": key}))
        })?;
        if !value_ok(spec, value) {
            return Err(invalid(key));
        }
    }
    Ok(())
}

fn string_ok(spec: &Value, value: &str) -> bool {
    let min = spec["minLength"].as_u64().unwrap_or(0) as usize;
    value.chars().count() >= min
        && match spec["format"].as_str() {
            Some("id") => is_id(value),
            Some("sha256") => is_sha256(value),
            Some(_) => false,
            None => true,
        }
        && spec["enum"]
            .as_array()
            .is_none_or(|values| values.iter().any(|v| v == value))
}

fn value_ok(spec: &Value, value: &Value) -> bool {
    match spec["type"].as_str() {
        Some("string") => value.as_str().is_some_and(|s| string_ok(spec, s)),
        Some("integer") => value.as_u64().is_some_and(|n| {
            n >= spec["minimum"].as_u64().unwrap_or(0)
                && n <= spec["maximum"].as_u64().unwrap_or(u64::MAX)
        }),
        Some("boolean") => value.is_boolean(),
        Some("array") => value.as_array().is_some_and(|items| {
            let min = spec["minItems"].as_u64().unwrap_or(0) as usize;
            let unique = !spec["uniqueItems"].as_bool().unwrap_or(false)
                || items
                    .iter()
                    .enumerate()
                    .all(|(i, v)| !items[..i].contains(v));
            items.len() >= min && unique && items.iter().all(|item| value_ok(&spec["items"], item))
        }),
        _ => false,
    }
}

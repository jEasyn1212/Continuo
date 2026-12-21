//! Local-only authorization for the resolved destination of an MCP credential.
//! No secret in a request, adapter input, preview, grant record or API result.
use super::{
    envelope,
    identity::{self, Backend},
    publish::Vault,
    LIST, MANIFEST,
};
use crate::{
    v2::{
        adapter::{
            host::{AdapterHost, AdapterStatus},
            transforms::{
                self,
                mcp::{self as mcp_codec, McpCodec},
            },
        },
        contract::{
            digest_json, is_id, is_sha256, node_sha256, redact, sha256_hex, Changeset, Code,
            Confirmation, ConfirmationBinding, EffectKind, Effects, FileChange, FileOp, Fragment,
            Instance, NodeState, PlanOp, RepoEntry, ResolvedMcp, ResolvedTarget, TxLock,
        },
        git::{
            control::Git,
            publish::{Drafts, Staging},
        },
        layout::single,
        library::Library,
        service::{Ctx, Handler, Prepared, ServiceEnv, Tx},
        writer::Writer,
    },
    Result,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    rc::Rc,
};

// D1 replaces this private path with use crate::v2::compose.
#[allow(dead_code)]
#[path = "../../compose/mod.rs"]
mod compose;
mod destination;
mod ledger;
mod private;
mod program;
mod publication;
mod resolve;
pub use ledger::rollback_plan;
use ledger::Ledger;
pub use publication::{Publication, PublicationState};
use resolve::{Batch, Route};

const WAIT: &str = "待配置";
fn pending() -> crate::Error {
    Code::Blocked.err(WAIT)
}

/// Trusted process-local adapter registry and environment *names*. The
/// interface may supply them from local configuration, never RPC parameters.
#[derive(Clone)]
pub struct Host {
    pub adapters: AdapterHost,
    pub versions: BTreeMap<String, String>,
    /// (expanded target, stdio command) -> absolute executable chosen by the local host.
    pub programs: BTreeMap<(String, String), PathBuf>,
    /// (expanded target, secret ID) -> already provisioned native variable.
    pub variables: BTreeMap<(String, String), String>,
}
impl Host {
    pub fn new(adapters: AdapterHost) -> Self {
        Self {
            adapters,
            versions: BTreeMap::new(),
            programs: BTreeMap::new(),
            variables: BTreeMap::new(),
        }
    }
}
thread_local! {
    static HOST: RefCell<Option<Rc<Host>>> = const { RefCell::new(None) };
}
pub fn with_host<T>(host: Rc<Host>, call: impl FnOnce() -> T) -> T {
    struct Restore(Option<Rc<Host>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            HOST.set(self.0.take());
        }
    }
    let _guard = Restore(HOST.replace(Some(host)));
    call()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Status {
    #[serde(rename = "待配置")]
    Pending,
    #[serde(rename = "已放行")]
    Granted,
}

/// Observe all live routes under the shared transaction lock. C4 calls
/// this on every effective-version change, including removal and rollback.
pub fn inspect(env: &ServiceEnv, lock: &TxLock, target: &str, id: &str) -> Result<Status> {
    let mut ledger = Ledger::load(env)?;
    let status = match Batch::read(env) {
        Ok(batch) => {
            ledger.retain(&batch.routes)?;
            match batch.unique(target, id) {
                Ok(i) if ledger.ready(&batch.routes[i])? => Status::Granted,
                _ => Status::Pending,
            }
        }
        Err(e) if Code::PlanChanged.is(&e) => return Ok(Status::Pending),
        Err(_) => {
            ledger.clear();
            Status::Pending
        }
    };
    ledger.apply(env, lock, private::Writes::default())?;
    Ok(status)
}

pub fn handler() -> Handler {
    Handler::Mutate { prepare, commit }
}
struct Grant {
    ledger: Ledger,
    batch: Batch,
    index: usize,
    slot: usize,
}
fn prepare(ctx: &Ctx, params: &Value) -> Result<Prepared> {
    if ctx.op.method != "secret.grant" {
        return Err(pending());
    }
    let id = params["id"].as_str().ok_or_else(pending)?;
    let target = params["target"].as_str().ok_or_else(pending)?;
    let batch = Batch::read(ctx.env).map_err(|_| pending())?;
    let mut ledger = Ledger::load(ctx.env).map_err(|_| pending())?;
    ledger.retain(&batch.routes)?;
    let index = batch.unique(target, id)?;
    let route = &batch.routes[index];
    let slot = route
        .slots
        .iter()
        .position(|s| s.id == id)
        .ok_or_else(pending)?;
    let selected = &route.slots[slot];
    let mode = selected
        .variable
        .as_ref()
        .map(|k| format!("原生环境变量 {k}"))
        .unwrap_or_else(|| "仅写入权限 0600 的本机配置".into());
    let before = digest_json(&(
        ledger.revision(),
        &batch.inputs,
        node_sha256(&route.before),
        &route.owners,
    ))?;
    let operations = digest_json(&(&route.fingerprint, slot, &route.entry))?;
    let binding = ConfirmationBinding::new(
        "secret.grant",
        vec![
            target.into(),
            id.into(),
            route.server.clone(),
            selected.label(),
        ],
        before,
        &batch.head,
        operations,
    );
    let mut effects = Effects::none();
    effects.push(
        EffectKind::SecretDestination,
        None,
        "向核对过的 MCP 字段放行密钥",
    );
    effects.push(
        EffectKind::McpConnection,
        None,
        "全部字段获准后写入这一个连接",
    );
    let summary = vec![
        format!(
            "设备名单第 {} 代，落点 {target}，连接 {}",
            batch.generation, route.server
        ),
        format!("去向 {}", route.display),
        format!("{id} → {}，{mode}", selected.label()),
        format!(
            "配置 {}，字段 {}",
            route.op.op.path().display(),
            route.pointer
        ),
        format!("放行指纹 {}", route.fingerprint),
    ];
    Ok(Prepared {
        binding,
        effects,
        summary,
        state: Box::new(Grant {
            ledger,
            batch,
            index,
            slot,
        }),
    })
}
fn commit(ctx: &Ctx, tx: Tx, prepared: Prepared, proof: Option<Confirmation>) -> Result<Value> {
    if ctx.op.method != "secret.grant"
        || !ctx.caller.can_confirm()
        || proof.as_ref().map(Confirmation::binding) != Some(prepared.binding.digest()?.as_str())
    {
        return Err(Code::NeedsLocalConfirmation.err(WAIT));
    }
    let Grant {
        mut ledger,
        batch,
        index,
        slot,
    } = *prepared.state.downcast::<Grant>().map_err(|_| pending())?;
    let route = &batch.routes[index];
    batch.check_release(ctx.env).map_err(|_| pending())?;
    ledger.approve(route, slot)?;
    let mut change = private::Writes::default();
    let status = if ledger.ready(route)? {
        let installed = batch
            .materialize(&tx.lock, route, &mut change)
            .map_err(|_| pending())?;
        ledger.installed(route, installed)?;
        Status::Granted
    } else {
        Status::Pending
    };
    batch.check_release(ctx.env).map_err(|_| pending())?;
    let receipt = ledger
        .apply(ctx.env, &tx.lock, change)
        .map_err(|_| pending())?;
    Ok(json!({"status":status,"receipt":receipt}))
}

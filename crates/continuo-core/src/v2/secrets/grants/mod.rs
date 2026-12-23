//! Local-only authorization for the resolved destination of an MCP credential.
//! No secret in a request, adapter input, preview, grant record or API result.
use super::{
    envelope,
    identity::{self, Backend},
    publish::Vault,
    sealed, LIST, MANIFEST,
};
use crate::v2::{
    compose, effective,
    effects::{EntryKey, Slot as EntrySlot},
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

mod destination;
mod ledger;
mod private;
mod program;
mod publication;
mod resolve;
use ledger::Ledger;
pub use ledger::{rollback_plan, rollback_plan_except};
pub use publication::{Publication, PublicationState};
use resolve::{Batch, Route};

const WAIT: &str = "待配置";
fn pending() -> crate::Error {
    reason("unsafe_destination")
}
fn reason(code: &str) -> crate::Error {
    Code::Blocked.err(WAIT).details(json!({"reason":code}))
}
fn diagnostic(e: crate::Error) -> crate::Error {
    if Code::NeedsLocalConfirmation.is(&e) || e.message == WAIT && Code::Blocked.is(&e) {
        e
    } else if Code::PlanChanged.is(&e) || Code::ExternalChange.is(&e) {
        reason("worktree_dirty")
    } else {
        reason("device_or_library")
    }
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

/// (target, connection, secret ID) of every live use, and whether it is released on this
/// machine. Unlike `inspect` it never writes. A use that is missing cannot be told right now:
/// its connection has a change that waits for a decision, or the live library is not the
/// published one. `None`: nothing is released, this device is not set up for it.
pub fn released(env: &ServiceEnv) -> Result<Option<BTreeMap<(String, String, String), bool>>> {
    let batch = match Batch::read(env) {
        Ok(batch) => batch,
        Err(e) if Code::PlanChanged.is(&e) => return Ok(Some(BTreeMap::new())),
        // `inspect` drops every grant in this state.
        Err(_) => return Ok(None),
    };
    let ledger = Ledger::load(env)?;
    let mut out = BTreeMap::new();
    for route in batch.routes.iter().filter(|r| r.active) {
        for (n, slot) in route.slots.iter().enumerate() {
            let key = (route.target.clone(), route.server.clone(), slot.id.clone());
            // One secret may fill several places of a connection: all of them count.
            let all = out.entry(key).or_insert(true);
            *all &= ledger.approved(route, n)?;
        }
    }
    Ok(Some(out))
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
    let batch = Batch::read(ctx.env).map_err(diagnostic)?;
    let mut ledger = Ledger::load(ctx.env).map_err(|_| reason("grant_ledger"))?;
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
        node_sha256(&batch.effective.node),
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
    let mut summary = vec![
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
    // Only reviewed symbolic data. Never serialize a native before-image.
    summary.push(format!("连接的全部目标字段 {}", route.entry));
    if let Some(mode) = route
        .before
        .as_ref()
        .and_then(NodeState::mode)
        .filter(|m| *m != 0o600)
    {
        summary.push(format!("写入时将本机配置权限从 {mode:04o} 收紧到 0600"));
    }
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
        mut batch,
        index,
        slot,
    } = *prepared.state.downcast::<Grant>().map_err(|_| pending())?;
    let route = &batch.routes[index];
    batch.check_release(ctx.env).map_err(diagnostic)?;
    ledger.approve(route, slot)?;
    let mut change = private::Writes::default();
    let status = if ledger.ready(route)? {
        let installed = batch
            .materialize(&tx.lock, route, &mut change)
            .map_err(diagnostic)?;
        ledger.installed(route, installed.clone())?;
        let live = &mut batch.effective;
        live.ledger.released.insert(
            EntryKey::new(&route.target, EntrySlot::Mcp, &route.server).to_string(),
            digest_json(&(&route.op, installed))?,
        );
        change
            .0
            .changes
            .push(live.ledger.change(ctx.env.paths(), &live.node)?);
        Status::Granted
    } else {
        // If this is the first of several fields, tighten the permissions
        // now so the next approval sees the same private destination.
        if let Some(NodeState::File { content, mode }) = &route.before {
            if *mode != 0o600 {
                change.0.changes.push(FileChange {
                    path: route.op.op.path().to_owned(),
                    before: route.before.clone(),
                    after: Some(NodeState::file_mode(content.clone(), 0o600)),
                    fragments: route.owners.clone(),
                });
            }
        }
        Status::Pending
    };
    batch.check_release(ctx.env).map_err(diagnostic)?;
    let receipt = ledger
        .apply(ctx.env, &tx.lock, change)
        .map_err(|_| reason("write_failed"))?;
    Ok(json!({"status":status,"receipt":receipt}))
}

/// A filtered adapter cannot attest to the bytes it never saw. The host
/// compares the symbolic operation and the raw member with C3's receipt.
pub(crate) fn installed(
    live: &effective::Ledger,
    target: &str,
    op: &PlanOp,
    raw: &Option<String>,
) -> Result<bool> {
    let [source] = op.sources.as_slice() else {
        return Ok(false);
    };
    if source.kind != crate::v2::contract::EntryKind::Mcp || raw.is_none() {
        return Ok(false);
    }
    let key = EntryKey::new(target, EntrySlot::Mcp, &source.id);
    Ok(live.released.get(&key.to_string()) == Some(&digest_json(&(op, digest_json(raw)?))?))
}

/// Do not replace a live credential with its handle on unrelated applies.
/// Run only on the host after shared planning and ownership checks. A
/// moving connection always installs the symbolic version first.
pub(crate) fn preserve(
    live: &effective::Ledger,
    target: &str,
    plan: &crate::v2::contract::Plan,
    changes: &mut Changeset,
    moving: impl Fn(&EntryKey) -> bool,
) -> Result<()> {
    if live.released.is_empty() {
        return Ok(());
    }
    for op in &plan.ops {
        let [source] = op.sources.as_slice() else {
            continue;
        };
        if source.kind != crate::v2::contract::EntryKind::Mcp
            || moving(&EntryKey::new(target, EntrySlot::Mcp, &source.id))
        {
            continue;
        }
        let FileOp::StructKey {
            format,
            path,
            pointer,
            ..
        } = &op.op
        else {
            continue;
        };
        let Some(c) = changes.changes.iter_mut().find(|c| &c.path == path) else {
            continue;
        };
        let Some(f) = c
            .fragments
            .iter_mut()
            .find(|f| f.locator.as_ref() == Some(pointer))
        else {
            continue;
        };
        let raw = transforms::fragment_sha256(&op.op, c.before.as_ref())?;
        if !installed(live, target, op, &raw)? {
            continue;
        }
        if f.readers != [target] || f.sources != op.sources {
            return Err(reason("shared_destination"));
        }
        let Some(NodeState::File {
            content,
            mode: 0o600,
        }) = &c.before
        else {
            return Err(reason("native_mode"));
        };
        let mut restore = private::Op(op.op.clone());
        if let FileOp::StructKey { value, .. } = &mut restore.0 {
            *value = transforms::structured::extract(
                *format,
                std::str::from_utf8(content).map_err(|_| pending())?,
                pointer,
            )?;
        }
        c.after = transforms::materialize(&restore.0, c.after.as_ref())?;
        f.sha256 = raw;
        // Preserve the exact original bytes on a no-op, including JSON spacing.
        if c.fragments.len() == 1 {
            c.after.clone_from(&c.before);
        }
    }
    Ok(())
}

/// Render both complete symbolic snapshots, including removed fields.
/// No native before-image or decrypted material can enter this review.
pub(crate) fn describe(
    summary: &mut Vec<String>,
    before: Option<&ResolvedMcp>,
    after: Option<&ResolvedMcp>,
) {
    for (label, item) in [("原连接", before), ("目标连接", after)] {
        if let Some(m) = item {
            summary.push(format!("{label} {} {} {}", m.id, m.transport, m.fields));
        }
    }
}

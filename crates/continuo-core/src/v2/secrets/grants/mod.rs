//! Local-only authorization for the resolved destination of an MCP credential.
//! No secret in a request, adapter input, preview, grant record or API result.
use super::{
    envelope,
    identity::{self, Backend},
    publish::Vault,
    sealed, LIST, MANIFEST,
};
use crate::v2::{
    compose,
    effective::{self, standing::Standing},
    effects::{secret_ids, EntryKey, Slot as EntrySlot},
};
use crate::{
    v2::{
        adapter::{
            host::{filter::arguments, AdapterHost, AdapterStatus},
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
        takeover::store::load_state,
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

pub(crate) mod again;
mod ahead;
mod destination;
mod found;
mod keep;
mod known;
mod ledger;
mod place;
mod private;
mod program;
pub(crate) use program::import_warning;
mod publication;
mod resolve;
pub(crate) mod revoke;
mod spots;
mod traces;
pub use ahead::{due, waits, Due};
pub(crate) use found::Found;
pub(crate) use keep::{connection, server, Keep, Kept, Left, Readers, Released};
use ledger::Ledger;
pub use ledger::{record_path, rollback_plan, rollback_plan_except, undone};
use place::Route;
pub use publication::{Publication, PublicationState};
use resolve::Batch;
pub(crate) use resolve::When;
pub(crate) use traces::{carry, follow, settle};
pub use traces::{Trace, Traces};

const WAIT: &str = "待配置";
/// The folder of the library is not as it was published.
const DIRTY: &str = "worktree_dirty";
/// That folder is still at an earlier version than what is published.
const BEHIND: &str = "worktree_behind";
fn pending() -> crate::Error {
    reason("unsafe_destination")
}
fn reason(code: &str) -> crate::Error {
    Code::Blocked.err(WAIT).details(json!({"reason":code}))
}
/// `e` with one more detail.
fn about(mut e: crate::Error, key: &str, value: Value) -> crate::Error {
    let mut details = e.details.take().unwrap_or_else(|| json!({}));
    if let Some(details) = details.as_object_mut() {
        details.insert(key.into(), value);
    }
    e.details(details)
}
/// Several connections of the landing take the secret, and nobody said which one is meant.
fn ambiguous(entries: impl Serialize) -> crate::Error {
    about(reason("ambiguous_route"), "entries", json!(entries))
}
/// `e` says why a secret cannot be released.
pub(crate) fn refused(e: &crate::Error) -> bool {
    Code::Blocked.is(e) && (e.message == WAIT || SAID.contains(&why(e)))
}
/// The reasons [`said`] has words for.
const SAID: [&str; 7] = [
    "unsafe_url",
    "program_invalid",
    "program_not_mapped",
    "variable_url",
    "native_changed",
    "no_route",
    "native_mode",
];
fn why(e: &crate::Error) -> &str {
    let details = e.details.as_ref();
    details.and_then(|d| d["reason"].as_str()).unwrap_or("")
}
/// Why `target` is given nothing, with the landing, the connection, the file and what to do.
fn said(mut e: crate::Error, target: &str, id: &str) -> crate::Error {
    if !refused(&e) || !SAID.contains(&why(&e)) {
        return e;
    }
    let details = e.details.clone().unwrap_or_default();
    let of = |key: &str| details[key].as_str().unwrap_or_default().to_owned();
    let (entry, path) = (of("entry"), of("path"));
    let connection = match entry.is_empty() {
        true => "连接".to_owned(),
        false => format!("连接「{entry}」"),
    };
    let (message, next) = match (why(&e), of("why").as_str()) {
        ("no_route", "not_here") => (
            format!("这台电脑没选配置 {target}，或者停用了它，没有要允许用密钥的连接"),
            "sync.status",
        ),
        ("no_route", _) => (
            format!("配置 {target} 没有用到密钥「{id}」的{connection}，不用允许"),
            "secret.list",
        ),
        ("unsafe_url" | "variable_url" | "program_invalid" | "program_not_mapped", _) => (
            format!("配置 {target} 的{connection}没允许用密钥：{}", of("says")),
            "secret.grant",
        ),
        ("native_mode", _) => {
            let words = match of("says") {
                words if words.is_empty() => "它的配置文件现在读不了，或者不能写".to_owned(),
                words => words,
            };
            let message = format!("配置 {target} 的{connection}没允许用密钥：{words}");
            (message, "secret.grant")
        }
        (_, "own") => (
            format!("配置 {target} 的{connection}还不能用密钥：{path} 里已有一条同名的，原来不是 Continuo 写的。先把它交给 Continuo，再允许用密钥"),
            "local.takeover_preview",
        ),
        (_, "not_applied") => (
            format!("配置 {target} 的{connection}还不能用密钥：这条连接还没写进这份配置。先写入，再允许用密钥"),
            "local.apply for this target",
        ),
        _ => (
            format!("配置 {target} 的{connection}没允许用密钥：{path} 里这一条被改过，和 Continuo 上次写的不一样。先选好留哪一份，再允许用密钥"),
            "local.reclaim_preview for this target and path",
        ),
    };
    e.message = message;
    about(about(e, "for", json!(target)), "next", json!(next))
}
/// What a person has to change in a file first is said as it is; everything else is `other`.
fn theirs(e: crate::Error, other: impl FnOnce() -> crate::Error) -> crate::Error {
    match transforms::in_their_hands(&e) {
        true => e,
        false => other(),
    }
}
fn diagnostic(e: crate::Error) -> crate::Error {
    if Code::NeedsLocalConfirmation.is(&e)
        || Code::ProbeFailed.is(&e)
        || refused(&e)
        || transforms::in_their_hands(&e)
        || keep::says_what(&e)
    {
        e
    } else if Code::PlanChanged.is(&e) || Code::ExternalChange.is(&e) {
        reason(DIRTY)
    } else {
        reason("device_or_library")
    }
}

/// Something this release rests on is no longer what was confirmed a moment ago.
fn changed(_: crate::Error) -> crate::Error {
    Code::PlanChanged.err("确认以后，这次允许用密钥所依据的内容又变了，什么都没写，请重新预览")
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
    /// Digest of the `programs.toml` the two maps came from, `None` without that file.
    pub mapping: Option<String>,
}
impl Host {
    pub fn new(adapters: AdapterHost) -> Self {
        Self {
            adapters,
            versions: BTreeMap::new(),
            programs: BTreeMap::new(),
            variables: BTreeMap::new(),
            mapping: None,
        }
    }
}

type Load = Rc<dyn Fn() -> Result<Rc<Host>>>;

/// Where the running operation gets its host from, and what it read last.
#[derive(Clone)]
struct Source {
    load: Load,
    read: Rc<RefCell<Option<Rc<Host>>>>,
}
impl Source {
    fn host(&self) -> Result<Rc<Host>> {
        let known = self.read.borrow().clone();
        if let Some(host) = known {
            return Ok(host);
        }
        let host = (self.load)()?;
        self.read.replace(Some(host.clone()));
        Ok(host)
    }
}
thread_local! {
    static HOST: RefCell<Option<Source>> = const { RefCell::new(None) };
}

/// Run `call` with one fixed host.
pub fn with_host<T>(host: Rc<Host>, call: impl FnOnce() -> T) -> T {
    with_host_from(move || Ok(host.clone()), call)
}

/// Run `call` with the host `load` reads from this machine: when it is first needed, and again
/// after every [`refresh`]. A person may take minutes to confirm and a remote to answer; what
/// this machine's files said before that is not what they say now.
pub fn with_host_from<T>(
    load: impl Fn() -> Result<Rc<Host>> + 'static,
    call: impl FnOnce() -> T,
) -> T {
    struct Restore(Option<Source>);
    impl Drop for Restore {
        fn drop(&mut self) {
            HOST.set(self.0.take());
        }
    }
    let _guard = Restore(HOST.replace(Some(Source {
        load: Rc::new(load),
        read: Rc::default(),
    })));
    call()
}

/// Forget what the host read about this machine. Called whenever the transaction lock is taken
/// and when a round starts, so nothing read earlier decides what is written under the lock.
pub fn refresh() {
    HOST.with_borrow(|source| {
        if let Some(source) = source {
            source.read.take();
        }
    });
}

/// The host of the running operation. An error here is about this machine's own files: nothing
/// is known about any release then, so none is dropped for it.
fn host(env: &ServiceEnv) -> Result<Rc<Host>> {
    let Some(source) = HOST.with_borrow(Clone::clone) else {
        return Ok(Rc::new(Host {
            mapping: mapping(env)?,
            ..Host::new(env.adapters())
        }));
    };
    source.host()
}

/// Digest of this machine's `programs.toml` as it is now.
fn mapping(env: &ServiceEnv) -> Result<Option<String>> {
    Ok(env.programs()?.map(|text| sha256_hex(text.as_bytes())))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Status {
    #[serde(rename = "待配置")]
    Pending,
    #[serde(rename = "已放行")]
    Granted,
    /// For a landing that is not to be written yet: applying it writes the secret.
    #[serde(rename = "已记下")]
    Recorded,
}

/// One use of a secret on this machine, and whether it is released.
#[derive(Clone, Debug)]
pub struct Use {
    pub program: Option<Value>,
    pub status: Status,
    /// Who reads the place too once a landing that is not to be written yet is applied.
    pub with: Option<BTreeSet<String>>,
    /// Agents that read the file too through a link of their own, in words.
    pub beside: BTreeSet<String>,
    /// Those of them who were not there when it was released: the release does not count.
    pub newcomers: BTreeSet<String>,
    /// What the person has to do about the file before anything can be released into it.
    pub why: Option<String>,
}

impl Use {
    pub fn pending() -> Self {
        Self {
            status: Status::Pending,
            program: None,
            with: None,
            beside: BTreeSet::new(),
            newcomers: BTreeSet::new(),
            why: None,
        }
    }
}

/// What [`released`] says.
#[derive(Default)]
pub struct Uses {
    /// By landing, connection and secret ID.
    pub by: BTreeMap<(String, String, String), Use>,
    /// Landings that are not to be written yet: what they take is only in `by`.
    pub asleep: BTreeSet<String>,
    /// Landings of the layout that work on this machine; `None` when that cannot be told now.
    pub here: Option<BTreeSet<String>>,
}

/// Says nothing about any release: the library is moving, or an agent did not say its version.
/// What is released stays on record.
fn unsettled(e: &crate::Error) -> bool {
    Code::PlanChanged.is(e) || Code::ProbeFailed.is(e)
}

/// Observe all live routes under the shared transaction lock. C4 calls
/// this on every effective-version change, including removal and rollback.
pub fn inspect(
    env: &ServiceEnv,
    lock: &TxLock,
    target: &str,
    entry: &str,
    id: &str,
) -> Result<Status> {
    let mut ledger = Ledger::load(env)?;
    let status = match Batch::read(env, host(env)?) {
        Ok(batch) => {
            ledger.retain(&batch)?;
            match batch.find(target, id, Some(entry)) {
                Ok(i) if !batch.asleep.contains(target) && ledger.ready(&batch.routes[i])? => {
                    Status::Granted
                }
                _ => Status::Pending,
            }
        }
        Err(e) if unsettled(&e) => return Ok(Status::Pending),
        Err(_) => {
            ledger.clear();
            Status::Pending
        }
    };
    ledger.apply(env, lock, private::Writes::default())?;
    Ok(status)
}

/// What is released on this machine, for showing it.
#[derive(Default)]
pub(crate) struct State {
    /// Every live use, and what is known about it. One that is missing cannot be told right now:
    /// its connection has a change that waits for a decision, or the live library is not the
    /// published one. `None`: nothing is released, this device is not set up for it.
    pub uses: Option<Uses>,
    /// What was released and does not count any more.
    pub lapsed: Vec<again::Lapsed>,
    /// It is the folder of the library that keeps anything from being told.
    pub dirty: bool,
    /// The library here is ahead of the published one: a sync settles that.
    pub sync_first: bool,
    /// Its folder is behind: a sync settles that too, unless something keeps it there.
    pub behind: bool,
    batch: Option<Batch>,
}
impl State {
    /// Where the secrets were opened already, looking for values a person wrote, the lapsed
    /// also say whether their value is another one now. Nothing is opened for it.
    pub fn compare(&mut self, opened: &Released) {
        let library = opened.library.get().and_then(Option::as_ref);
        if let Some((batch, reader)) = self.batch.take().zip(library.and_then(|l| l.opened())) {
            self.lapsed
                .iter_mut()
                .for_each(|l| l.compare(&batch, reader));
        }
    }
}

/// Unlike `inspect` it never writes.
pub(crate) fn released(env: &ServiceEnv) -> Result<State> {
    released_when(env, When::Now)
}

pub(crate) fn released_when(env: &ServiceEnv, when: When) -> Result<State> {
    let batch = match Batch::read_when(env, host(env)?, when) {
        Ok(batch) => batch,
        Err(e) => {
            let (dirty, behind) = (why(&e) == DIRTY, why(&e) == BEHIND);
            return Ok(State {
                // `inspect` drops every grant in any other state.
                uses: unsettled(&e).then(Uses::default),
                sync_first: Code::PlanChanged.is(&e) && !dirty && !behind,
                dirty,
                behind,
                ..State::default()
            });
        }
    };
    let mut ledger = Ledger::or_afresh(env)?;
    // What the next write would drop does not count now either.
    ledger.retain(&batch)?;
    let lapsed = again::lapsed(&batch, &ledger)?;
    if ledger.lost().is_some() {
        return Ok(State {
            lapsed,
            batch: Some(batch),
            ..State::default()
        });
    }
    let mut out: BTreeMap<_, Use> = BTreeMap::new();
    for route in batch.routes.iter().chain(&batch.ahead) {
        for (n, slot) in route.asks.slots.iter().enumerate() {
            let status = match (ledger.approved(route, n)?, route.ahead) {
                (false, _) => Status::Pending,
                (true, false) => Status::Granted,
                (true, true) => Status::Recorded,
            };
            for (target, _) in route.takers.iter().filter(|(_, bound)| bound.is_some()) {
                // One that is open has its own place, whatever is recorded for the others.
                if route.ahead != batch.asleep.contains(target) {
                    continue;
                }
                let with = route.ahead.then(|| {
                    let all = route.readers().into_iter();
                    all.filter(|id| id != target).map(str::to_owned).collect()
                });
                let key = (target.clone(), route.server.clone(), slot.id.clone());
                // One secret may fill several places of a connection: all of them count.
                let words = |all: Vec<&str>| all.into_iter().map(str::to_owned).collect();
                let use_ = out.entry(key).or_insert(Use {
                    program: route.asks.program.info.as_ref().map(|p| json!(p)),
                    status,
                    with,
                    beside: route.beside.values().cloned().collect(),
                    newcomers: words(ledger.newcomers(route)?),
                    why: route
                        .asks
                        .program
                        .info
                        .as_ref()
                        .and_then(|p| p.error.clone()),
                });
                if status == Status::Pending {
                    use_.status = status;
                }
            }
        }
    }
    // What was released where nothing can be judged for good is dropped with the next write.
    for stopped in batch.stopped.iter().filter(|s| !s.unsettled) {
        let details = stopped.error.details.as_ref();
        let says = details.and_then(|d| d["says"].as_str());
        for (server, id) in &stopped.uses {
            let key = (stopped.target.clone(), server.clone(), id.clone());
            let mut now = Use::pending();
            now.why = says.map(str::to_owned);
            now.program = details.and_then(|d| d.get("program")).cloned();
            out.insert(key, now);
        }
    }
    Ok(State {
        uses: Some(Uses {
            by: out,
            asleep: batch.asleep.clone(),
            here: Some(batch.here.clone()),
        }),
        lapsed,
        batch: Some(batch),
        ..State::default()
    })
}

pub fn handler() -> Handler {
    Handler::Mutate { prepare, commit }
}
struct Grant {
    target: String,
    ledger: Ledger,
    batch: Batch,
    index: usize,
    slots: Vec<usize>,
}
fn prepare(ctx: &Ctx, params: &Value) -> Result<Prepared> {
    if ctx.op.method != "secret.grant" {
        return Err(pending());
    }
    let id = params["id"].as_str().ok_or_else(pending)?;
    let target = params["target"].as_str().ok_or_else(pending)?;
    let batch = Batch::chosen(ctx.env, params)?;
    let mut ledger = Ledger::or_afresh(ctx.env)?;
    ledger.retain(&batch)?;
    // Nothing can be applied either until the record is back.
    let takeover = load_state(ctx.env.paths()).map_err(|_| reason("takeover_state"))?;
    if takeover.lost {
        Standing::Lost.check(target)?;
    }
    // Nor is one written while an earlier tool writes there again.
    if batch.written_back.contains(target) {
        Standing::WrittenBack.check(target)?;
    }
    let found = batch.find(target, id, params["entry"].as_str());
    let index = found.map_err(|e| said(e, target, id))?;
    let route = &batch.of(target)[index];
    route.require_program()?;
    let ahead = route.ahead;
    // A connection may take the same secret in several places: they are shown and released
    // together.
    let all = &route.asks.slots;
    let slots: Vec<usize> = (0..all.len()).filter(|n| all[*n].id == id).collect();
    if slots.is_empty() {
        return Err(pending());
    }
    let config = route.path.display();
    let readers = route.readers();
    let before = digest_json(&(
        ledger.revision(),
        node_sha256(&batch.effective.node),
        &batch.inputs,
        node_sha256(&route.before),
        &route.owners,
    ))?;
    let operations = digest_json(&(
        &route.fingerprint,
        &slots,
        &route.asks.entry,
        &route.takers,
        &readers,
        &route.beside,
    ))?;
    let mut scope = vec![target.into(), id.into(), route.server.clone()];
    scope.extend(slots.iter().map(|n| all[*n].label()));
    scope.extend(readers.iter().map(|id| format!("reader:{id}")));
    scope.extend(route.beside.keys().map(|id| format!("beside:{id}")));
    if ahead {
        scope.push("ahead".into());
    }
    let binding = ConfirmationBinding::new("secret.grant", scope, before, &batch.head, operations);
    let mut effects = Effects::none();
    effects.push(
        EffectKind::SecretDestination,
        None,
        format!("密钥「{id}」会交给上面这个程序或地址"),
    );
    effects.push(
        EffectKind::McpConnection,
        None,
        match ahead {
            true => "现在不写 agent 的配置。等连接用的密钥都得到允许，写入或交接这份配置时再一起写",
            false => "连接用的密钥都得到允许后，才写进 agent 的配置",
        },
    );
    let mut summary = vec![
        format!(
            "把密钥「{id}」交给配置 {target} 的 MCP 连接「{}」使用",
            route.server
        ),
        format!("去向：{}", route.display),
    ];
    if ahead {
        summary.insert(
            0,
            format!("配置 {target} 还没写进 agent。这次只记下许可，不改文件。以后写入或交接时才会写，那时的确认里会列出来。在那以前内容或位置变了，要再允许一次"),
        );
    }
    summary.extend(route.placed(&slots));
    if !route.by_hand.is_empty() {
        let lines = found::numbers(&route.by_hand.iter().copied().collect());
        let draft = match route.draft {
            true => "，不是你存好、还没发布的新值。要用新值，先发布再允许用密钥",
            false => "",
        };
        summary.push(format!(
            "{config} 第 {lines} 行现在是手写的密钥，这一条的其他内容没有变；允许后密钥用知识库里现在的值{draft}"
        ));
    }
    if !route.elsewhere.is_empty() {
        let lines = found::numbers(&route.elsewhere.iter().copied().collect());
        summary.push(format!(
            "{config} 第 {lines} 行另有一份这个密钥，不在这个连接里，允许用密钥时不动它；不需要就打开这个文件，把那一份删掉"
        ));
    }
    let users = route.recorded();
    if users.len() > 1 {
        summary.push(format!(
            "这几份配置都有这个连接，也都读 {config}。允许后都能用：{}",
            users.join("、")
        ));
    }
    let only = only_read(route);
    if !only.is_empty() {
        summary.push(format!(
            "这几份配置没有这个连接，但也读 {config}，同样读得到密钥：{}",
            only.join("、")
        ));
    }
    summary.extend(route.looking_on());
    // The connection is released as a whole: what else it sends or is given is said too.
    for (name, value) in settings(&route.asks.entry) {
        if !["命令", "地址", "工作目录"].contains(&name.as_str()) {
            summary.push(format!("这个连接的{name}：{value}"));
        }
    }
    // Only reviewed symbolic data. Never serialize a native before-image.
    let details = vec![
        format!(
            "连接写进配置后的全部设置 {}",
            arguments::display(&route.asks.entry)
        ),
        format!("在配置里的位置 {}", route.pointer),
        format!("能打开密钥的电脑名单，第 {} 代", batch.generation),
        format!("许可指纹 {}", route.fingerprint),
    ];
    if let Some(mode) = loose(route) {
        summary.push(format!("写入时把这个文件的权限从 {mode:04o} 收紧到 0600"));
    }
    summary.extend(ledger.lost());
    Ok(Prepared {
        binding,
        effects,
        summary,
        details,
        state: Box::new(Grant {
            target: target.to_owned(),
            ledger,
            batch,
            index,
            slots,
        }),
    })
}

/// Landings that have no such connection and read the file all the same.
fn only_read(route: &Route) -> Vec<&str> {
    let users = route.recorded();
    let mut readers = route.readers();
    readers.retain(|id| !users.iter().any(|user| user == id));
    readers.into_iter().collect()
}

/// The file's mode, where others may read it.
fn loose(route: &Route) -> Option<u32> {
    let mode = route.before.as_ref().and_then(NodeState::mode);
    mode.filter(|mode| *mode != 0o600)
}

/// Why nothing was written for a place.
enum Failed {
    /// What it rests on is no longer what was confirmed.
    Changed(crate::Error),
    Refused(crate::Error),
    Writing(crate::Error),
}

/// Releases `slots` of one place: its file, what is live and the record in one transaction.
/// Afterwards `batch` and `ledger` are what this machine has then, for the next place.
fn release(
    env: &ServiceEnv,
    lock: &TxLock,
    ledger: &mut Ledger,
    batch: &mut Batch,
    index: usize,
    slots: &[usize],
) -> std::result::Result<(Status, Option<String>), Failed> {
    let route = &batch.routes[index];
    let (mut next, mut live) = (ledger.clone(), batch.effective.clone());
    let mut change = private::Writes::default();
    let mut plan = || -> Result<Status> {
        for slot in slots {
            next.approve(route, *slot)?;
        }
        if !next.ready(route)? {
            // If this is the first of several fields, tighten the permissions
            // now so the next approval sees the same private destination.
            if let Some(NodeState::File { content, mode }) = &route.before {
                if *mode != 0o600 {
                    change.0.changes.push(FileChange {
                        path: route.path.clone(),
                        before: route.before.clone(),
                        after: Some(NodeState::file_mode(content.clone(), 0o600)),
                        fragments: route.owners.clone(),
                    });
                }
            }
            return Ok(Status::Pending);
        }
        let installed = batch.materialize(lock, route, &mut change)?;
        next.installed(route, installed.clone(), batch.basis(route)?)?;
        let evidence = digest_json(&(&route.asks.op, installed))?;
        for target in route.readers() {
            live.ledger
                .released
                .insert(keep::released_as(target, &route.server), evidence.clone());
        }
        let secrets = route.asks.slots.iter().map(|s| s.id.clone());
        traces::note(&mut live.ledger, env.paths(), &route.path, secrets)?;
        let known = live.ledger.change(lock, &live.node)?;
        live.node.clone_from(&known.after);
        change.0.changes.push(known);
        Ok(Status::Granted)
    };
    let status = plan().map_err(Failed::Refused)?;
    batch.check_release(env, [route]).map_err(Failed::Changed)?;
    let path = route.path.clone();
    let wrote = change.0.changes.iter().find(|c| c.path == path);
    let wrote = wrote.map(|c| (private::Node(c.after.clone()), c.fragments.clone()));
    let inputs = batch
        .remember(env, route, &mut change)
        .map_err(Failed::Changed)?;
    let receipt = next.put(env, lock, change).map_err(Failed::Writing)?;
    batch.inputs = inputs;
    (*ledger, batch.effective) = (next, live);
    if let Some((after, owners)) = wrote {
        let same = batch.routes.iter_mut().filter(|r| r.path == path);
        same.for_each(|r| r.wrote(&after.0, &owners));
    }
    Ok((status, receipt))
}

/// Releases `slots` of one place whose landings are not to be written yet: only the record
/// says so ([`ahead`]).
fn record(
    env: &ServiceEnv,
    lock: &TxLock,
    ledger: &mut Ledger,
    batch: &Batch,
    index: usize,
    slots: &[usize],
) -> std::result::Result<(Status, Option<String>), Failed> {
    let route = &batch.ahead[index];
    let mut plan = || -> Result<Status> {
        for slot in slots {
            ledger.approve(route, *slot)?;
        }
        Ok(match ledger.ready(route)? {
            true => Status::Recorded,
            false => Status::Pending,
        })
    };
    let status = plan().map_err(Failed::Refused)?;
    batch.check_release(env, [route]).map_err(Failed::Changed)?;
    let mut writes = private::Writes::default();
    batch
        .remember(env, route, &mut writes)
        .map_err(Failed::Changed)?;
    let receipt = ledger.put(env, lock, writes);
    Ok((status, receipt.map_err(Failed::Writing)?))
}

fn commit(ctx: &Ctx, tx: Tx, prepared: Prepared, proof: Option<Confirmation>) -> Result<Value> {
    if ctx.op.method != "secret.grant"
        || !ctx.caller.can_confirm()
        || proof.as_ref().map(Confirmation::binding) != Some(prepared.binding.digest()?.as_str())
    {
        return Err(Code::NeedsLocalConfirmation.err(WAIT));
    }
    let Grant {
        target,
        mut ledger,
        mut batch,
        index,
        slots,
    } = *prepared.state.downcast::<Grant>().map_err(|_| pending())?;
    let ahead = batch.asleep.contains(&target);
    let route = match ahead {
        true => &batch.ahead[index],
        false => &batch.routes[index],
    };
    batch.check_release(ctx.env, [route]).map_err(changed)?;
    let targets = json!(route.recorded());
    let entry = route.server.clone();
    let done = match ahead {
        true => record(ctx.env, &tx.lock, &mut ledger, &batch, index, &slots),
        false => release(ctx.env, &tx.lock, &mut ledger, &mut batch, index, &slots),
    };
    let (status, receipt) = done.map_err(|failed| match failed {
        Failed::Changed(e) => changed(e),
        Failed::Refused(e) => diagnostic(e),
        Failed::Writing(_) => reason("write_failed"),
    })?;
    Ok(json!({"status":status,"receipt":receipt,"entry":entry,"targets":targets}))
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

/// A connection's settings one by one, every one of them, in the words of the summary.
fn settings(fields: &Value) -> Vec<(String, String)> {
    let plain = |v: &Value| match v {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    };
    // An argument with a space must not look like two.
    let word = |v: &Value| match v {
        Value::String(text)
            if !text.is_empty()
                && !text.contains(|c: char| c.is_whitespace() || "\"'\\".contains(c)) =>
        {
            text.clone()
        }
        other => other.to_string(),
    };
    let mut out = Vec::new();
    let fields = arguments::display(fields);
    let Some(fields) = fields.as_object() else {
        return vec![("设置".into(), fields.to_string())];
    };
    if let Some(command) = fields.get("command") {
        let mut line = word(command);
        match fields.get("args") {
            Some(Value::Array(args)) => {
                for arg in args {
                    line.push(' ');
                    line.push_str(&word(arg));
                }
            }
            Some(other) => line.push_str(&format!(" {other}")),
            None => {}
        }
        out.push(("命令".into(), line));
    }
    for (key, value) in fields {
        match (key.as_str(), value) {
            ("command", _) => {}
            ("args", _) if fields.contains_key("command") => {}
            ("url", value) => out.push(("地址".into(), plain(value))),
            ("cwd", value) => out.push(("工作目录".into(), plain(value))),
            ("headers", Value::Object(map)) => {
                out.extend(map.iter().map(|(k, v)| (format!("请求头 {k}"), plain(v))))
            }
            ("env", Value::Object(map)) => {
                out.extend(map.iter().map(|(k, v)| (format!("环境变量 {k}"), plain(v))))
            }
            (key, value) => out.push((format!("设置 {key}"), value.to_string())),
        }
    }
    out
}

/// What a connection does before and after: the command or address it uses, the secrets it is
/// given, everything that changes and everything that goes away in the summary, both complete
/// symbolic snapshots in the details. No native before-image or decrypted material can enter this review.
pub(crate) fn describe(
    summary: &mut Vec<String>,
    details: &mut Vec<String>,
    before: Option<&ResolvedMcp>,
    after: Option<&ResolvedMcp>,
) {
    let Some(id) = after.or(before).map(|m| &m.id) else {
        return;
    };
    let old = before.map(|m| settings(&m.fields)).unwrap_or_default();
    let new = after.map(|m| settings(&m.fields)).unwrap_or_default();
    let of = |all: &[(String, String)], name: &str| {
        all.iter().find(|(n, _)| n == name).map(|(_, v)| v.clone())
    };
    for (name, value) in &new {
        match of(&old, name) {
            Some(was) if was != *value => {
                summary.push(format!("「{id}」的{name}：{was} → {value}"))
            }
            Some(_)
                if name == "命令"
                    && before.map(|m| &m.fields["args"]) != after.map(|m| &m.fields["args"]) =>
            {
                summary.push(format!(
                    "「{id}」的命令参数有变化（部分内容不显示）：{value}"
                ))
            }
            // A secret that stays goes to whatever the command or address is now.
            Some(_) if name == "命令" || name == "地址" || value.contains("${secret:") => {
                summary.push(format!("「{id}」的{name}（不变）：{value}"))
            }
            Some(_) => {}
            None => summary.push(format!("「{id}」的{name}：{value}")),
        }
    }
    for (name, was) in &old {
        if of(&new, name).is_none() {
            summary.push(format!("「{id}」去掉{name}，原来是：{was}"));
        }
    }
    for (label, item) in [("原来", before), ("之后", after)] {
        if let Some(m) = item {
            details.push(format!(
                "「{}」{label}的全部设置 {} {}",
                m.id,
                m.transport,
                arguments::display(&m.fields)
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn connection(transport: &str, fields: Value) -> ResolvedMcp {
        ResolvedMcp {
            id: "press".into(),
            layer: crate::v2::contract::Layer::Common,
            transport: transport.into(),
            fields,
            sha256: String::new(),
        }
    }

    fn words(before: Option<&ResolvedMcp>, after: Option<&ResolvedMcp>) -> Vec<String> {
        let (mut summary, mut details) = (Vec::new(), Vec::new());
        describe(&mut summary, &mut details, before, after);
        for m in [before, after].into_iter().flatten() {
            let whole = m.fields.to_string();
            assert!(details.iter().any(|d| d.ends_with(&whole)), "{details:?}");
        }
        summary
    }

    #[test]
    fn a_connection_is_told_setting_by_setting() {
        let old = connection(
            "stdio",
            json!({"command": "npx", "args": ["-y", "paper server"], "cwd": "desk",
                   "env": {"TOKEN": "${secret:press}"}}),
        );
        assert_eq!(
            words(None, Some(&old)),
            [
                "「press」的命令：npx -y \"paper server\"",
                "「press」的工作目录：desk",
                "「press」的环境变量 TOKEN：${secret:press}",
            ]
        );
        // One variable changes and one goes away: what runs is still said.
        let mut new = old.clone();
        new.fields = json!({"command": "npx", "args": ["-y", "paper server"],
                            "env": {"TOKEN": "${secret:other}"}, "x": {"codex": {"tools": 3}}});
        assert_eq!(
            words(Some(&old), Some(&new)),
            [
                "「press」的命令（不变）：npx -y \"paper server\"",
                "「press」的环境变量 TOKEN：${secret:press} → ${secret:other}",
                "「press」的设置 x：{\"codex\":{\"tools\":3}}",
                "「press」去掉工作目录，原来是：desk",
            ]
        );
        // The address changes and the secret stays: it goes to the new one.
        let http = |url: &str| {
            let headers = json!({"Authorization": "Bearer ${secret:press}", "X-Desk": "a"});
            connection("http", json!({"url": url, "headers": headers}))
        };
        assert_eq!(
            words(
                Some(&http("https://press.invalid/")),
                Some(&http("https://other.invalid/"))
            ),
            [
                "「press」的请求头 Authorization（不变）：Bearer ${secret:press}",
                "「press」的地址：https://press.invalid/ → https://other.invalid/",
            ]
        );
        let http = connection(
            "http",
            json!({"url": "https://press.invalid/", "headers": {"X-Desk": "a"}}),
        );
        assert_eq!(
            words(Some(&http), None),
            [
                "「press」去掉请求头 X-Desk，原来是：a",
                "「press」去掉地址，原来是：https://press.invalid/",
            ]
        );
    }
}

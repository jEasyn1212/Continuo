//! `Service::call`: the single entry point for App, Web, CLI and MCP (A0, then A6 and D1).
//!
//! Fixed order, every step before any side effect of the next:
//! 1. method in the catalog, else `unknown_method`;
//! 2. caller policy covers the operation's access, else `permission_denied`;
//! 3. input ≤ 1 MiB; no parameter that tries to carry a confirmation; schema;
//! 4. `Confirm::Always` operations from callers that cannot confirm → `needs_local_confirmation`;
//! 5. no registered handler → `not_implemented`;
//! 6. read handlers run. Mutating handlers `prepare` (no side effects) and `authorize` decides
//!    from the real plan; then the service asks the agents once more whether they still have the
//!    versions the plan was made for (each was asked only once until then, see
//!    `adapter::host::probes`), takes the one `TxLock`, makes sure that the programs that
//!    answered are still there, recovers any unfinished writer or Git transaction, runs
//!    `prepare` again under the lock and requires the same binding and effects
//!    (`confirmation_stale` when a confirmation was given, `plan_changed` otherwise), and only
//!    then calls `commit` with the lock and the confirmation proof.
//!
//! No agent is ever waited for while the `TxLock` is held: what needs a version nobody asked
//! for yet gives the lock back, asks and starts over (`asked_first`).
//!
//! Error messages are fixed strings; caller-supplied names and values never appear in them.
mod adapter_ops;
mod batch_ops;
mod beside;
mod drift_ops;
mod effective_ops;
mod entry_ops;
mod file_view;
mod handlers;
mod history_view;
mod import_ops;
mod installs;
mod interrupted;
mod later;
mod leaving;
mod library_ops;
mod link_ops;
mod native_ops;
pub(crate) mod onlookers;
mod own_places;
mod receipts;
mod releases;
mod repo_ops;
pub(crate) mod retention;
mod round_ops;
mod shared;
mod state;
mod sync_ops;
mod takeover_ops;
mod targets;
mod unchanged;
mod vars_ops;
mod vendor_ops;

use super::{
    adapter::host::{probes::Want, AdapterHost, Probes},
    contract::{
        authorize_with, catalog::Confirm, catalog::Operation, error::Code, is_id, is_sha256,
        operation, Caller, Confirmation, ConfirmationBinding, Effects, LegacyDirs, LocalPaths,
        Origin, PathGuard, Recovery, RecoveryReport, RoundLock, TxLock,
    },
    diff::Differ,
    effective::status::Status,
    git::{control::Git, publish::Staging},
    secrets::sealed::Confidential,
    writer::{SwitchOutcome, Writer},
};
use crate::{Error, Result};
use serde_json::{json, Value};
use std::{
    any::Any,
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

pub use handlers::Handler;
pub(super) use library_ops::released_again;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HandlerKind {
    Read,
    Mutate,
}

const INPUT_LIMIT: usize = 1024 * 1024;

/// How long a call waits for the local transaction lock before it answers `busy`.
const LOCK_WAIT: Duration = Duration::from_secs(10);

/// How long a person's call waits for another sync round or publication before it answers
/// `syncing`: longer than a whole background round, so approving or revoking a device beside
/// one gets its turn. Nothing else is held while waiting.
const ROUND_WAIT: Duration = Duration::from_secs(60);

/// Paths the service works with. Construction refuses configuration roots that are, contain,
/// or lie inside a 0.7 data directory, and only reads the file system to resolve HOME to its
/// physical path: a home reached through a symbolic link (macOS `/var` → `/private/var`, an
/// automounted home) has one spelling everywhere, so `local.apply`, drift, C4 and C5 record and
/// compare the same native paths (the planner merges by physical path).
#[derive(Debug, Clone)]
pub struct ServiceEnv {
    home: PathBuf,
    paths: LocalPaths,
    guard: PathGuard,
    mirrors: BTreeMap<String, String>,
    lock_wait: Duration,
    round_wait: Duration,
    record_wait: Duration,
    network: Option<Duration>,
    probes: Probes,
    page: bool,
}

/// What a page reads to show where things stand. Asking an agent for its version can take
/// seconds, and these also hold the lock everyone else waits for.
const SHOWN: [&str; 7] = [
    "adapter.list",
    "library.list",
    "library.read",
    "local.scan",
    "local.status",
    "secret.list",
    "sync.held",
];

impl ServiceEnv {
    /// Default layout: `<home>/.config/continuo`.
    pub fn new(home: PathBuf, legacy: LegacyDirs) -> Result<Self> {
        let home = super::contract::paths::physical_path(&home);
        let paths = LocalPaths::for_home(&home);
        Self::with_paths(home, paths, legacy)
    }

    pub fn with_paths(home: PathBuf, paths: LocalPaths, legacy: LegacyDirs) -> Result<Self> {
        if !home.is_absolute() {
            return Err(Code::OutOfScope.err("home must be absolute"));
        }
        let home = super::contract::paths::physical_path(&home);
        // Both spellings of every 0.7 directory are refused lexically.
        let guard = PathGuard::new(home.clone(), legacy.with_physical())?;
        guard.refuse(paths.config_dir())?;
        Ok(Self {
            home,
            paths,
            guard,
            mirrors: BTreeMap::new(),
            lock_wait: LOCK_WAIT,
            round_wait: ROUND_WAIT,
            record_wait: round_ops::RECORD,
            network: None,
            probes: Probes::default(),
            page: false,
        })
    }

    /// Test seam: reach the third-party source `repo` at `url`. No environment variable, setting
    /// or request parameter does this.
    #[doc(hidden)]
    pub fn with_mirror(mut self, repo: &str, url: &str) -> Self {
        self.mirrors.insert(repo.into(), url.into());
        self
    }

    /// Test seam: look for the agents' programs in `shared` instead of the directories every
    /// account of this machine shares. No environment variable, setting or parameter does this.
    #[doc(hidden)]
    pub fn with_programs_in(mut self, shared: impl IntoIterator<Item = PathBuf>) -> Self {
        self.probes = self.probes.looking_in(shared);
        self
    }

    /// Test seam: how long an agent may take to say its version. No environment variable,
    /// setting or parameter does this.
    #[doc(hidden)]
    pub fn with_version_wait(mut self, patience: Duration) -> Self {
        self.probes = self.probes.waiting(patience);
        self
    }

    /// The same machine for an interface that keeps running and reads again by itself (the App,
    /// the Web bridge). What it only shows never waits for an agent to say its version: the
    /// answer carries `asking`, the agents it still has to come from, and is asked for again.
    pub fn for_page(mut self) -> Self {
        self.page = true;
        self
    }

    fn upstream_url<'a>(&'a self, repo: &'a str) -> &'a str {
        self.mirrors.get(repo).map_or(repo, String::as_str)
    }

    /// The same machine with another limit on waiting, for either lock.
    pub fn with_lock_wait(mut self, wait: Duration) -> Self {
        self.lock_wait = wait;
        self.round_wait = wait;
        self
    }

    /// The same machine with another limit on waiting to record a push that arrived. For tests.
    pub fn with_record_wait(mut self, wait: Duration) -> Self {
        self.record_wait = wait;
        self
    }

    /// The same machine with one limit for the network time of a sync round and for each Git
    /// command, whoever asks. For tests that hold the remote still.
    pub fn with_network_limit(mut self, limit: Duration) -> Self {
        self.network = Some(limit);
        self
    }

    fn git(&self) -> Git {
        let git = Git::default();
        match self.network {
            Some(limit) => Git::new(limit, git.output_limit()),
            None => git,
        }
    }

    /// The same machine for one operation: agents are asked for their versions once, and not at
    /// all by one that only looks while the program is the one that answered before.
    fn for_operation(&self, method: &str) -> Self {
        let want = match Service::handler_kind(method) {
            Some(HandlerKind::Read) if self.page && SHOWN.contains(&method) => Want::Shown,
            Some(HandlerKind::Read) => Want::Known { recent: self.page },
            _ => Want::Fresh,
        };
        // A plain read holds no lock and may wait where it is.
        let ahead = !matches!(handlers::handler(method), Some(Handler::Read(_)));
        Self {
            probes: self.probes.next_operation(want, ahead),
            ..self.clone()
        }
    }

    /// What this operation heard from the agents about their versions.
    pub fn probes(&self) -> &Probes {
        &self.probes
    }

    /// The trusted adapter host of this machine, with the versions this operation heard.
    pub(super) fn adapters(&self) -> AdapterHost {
        AdapterHost::new(&self.home).with_probes(self.probes.clone())
    }

    pub fn home(&self) -> &Path {
        &self.home
    }

    pub fn paths(&self) -> &LocalPaths {
        &self.paths
    }

    pub fn guard(&self) -> &PathGuard {
        &self.guard
    }

    /// Lexical check, no I/O: every caller-supplied or configured path passes here first.
    pub fn check_path(&self, path: &Path) -> Result<()> {
        self.guard.refuse(path)
    }

    /// Physical check before any I/O on a path (aliases of 0.7 directories, unapproved links).
    pub fn verify_path(&self, path: &Path) -> Result<()> {
        self.guard.verify(path)
    }

    /// Take the one local transaction lock, waiting for another holder up to the limit.
    pub fn lock(&self) -> Result<TxLock> {
        let lock =
            TxLock::acquire_within(&self.guard, &self.paths, self.lock_wait)?.asking_standing();
        state::sweep(&lock);
        super::secrets::grants::refresh();
        Ok(lock)
    }

    /// `<config>/programs.toml` as it is now (see `handlers::local_programs`).
    pub(crate) fn programs(&self) -> Result<Option<String>> {
        state::read_state(self, &self.paths.config_dir().join("programs.toml"))
    }

    /// Become the one operation that talks to the remote. Never while holding `lock()`.
    pub fn round(&self) -> Result<RoundLock> {
        RoundLock::acquire_within(&self.guard, &self.paths, self.round_wait)
    }

    /// Both locks, in their order, released together.
    fn lock_with_round(&self) -> Result<TxLock> {
        let round = self.round()?;
        Ok(self.lock()?.with_round(round))
    }

    /// The lock a change needs: with the round for one that must not run beside a sync.
    pub(crate) fn lock_for(&self, op: &Operation) -> Result<TxLock> {
        match excludes_rounds(op) {
            true => self.lock_with_round(),
            false => self.lock(),
        }
    }
}

/// Per-call context handed to handlers.
pub struct Ctx<'a> {
    pub env: &'a ServiceEnv,
    pub caller: &'a Caller,
    pub op: &'static Operation,
    /// The service's transaction lock, held around this handler: every locked read, the second
    /// `prepare` (D1), and the first one on a machine with local state. `None` otherwise; a
    /// handler that needs a lock there takes and drops its own.
    pub lock: Option<&'a TxLock>,
    /// The first `prepare` of this call, for the second one: what the person has confirmed.
    pub confirmed: Option<&'a Prepared>,
    source: &'a vendor_ops::Source,
}

/// Output of a mutating handler's side-effect-free first phase.
pub struct Prepared {
    /// What a confirmation would bind to.
    pub binding: ConfirmationBinding,
    /// Effects of the real plan (reported and derived); decide whether confirmation is needed.
    pub effects: Effects,
    /// What happens, in plain words, for the person who confirms; redacted before display.
    pub summary: Vec<String>,
    /// Digests, commits, fingerprints and complete settings, for whoever wants to compare them.
    pub details: Vec<String>,
    /// Handler-private plan carried to `commit` (downcast there).
    pub state: Box<dyn Any + Send>,
}

/// The transaction a `commit` runs in: the held lock and what recovery found.
pub struct Tx<'a> {
    pub lock: &'a TxLock,
    /// Writer recovery run before the second `prepare` (`Recovery::None` when there was no
    /// writer state yet).
    pub writer: RecoveryReport,
    /// What the person typed for this plan (`Handler::Typed`); never written down as it is.
    pub typed: Option<Box<dyn Any>>,
}

/// The parts of a changing operation (`Handler::Mutate`, `Handler::Typed`).
struct Change {
    prepare: fn(&Ctx, &Value) -> Result<Prepared>,
    ask: Option<fn(&Ctx, &Prepared) -> Result<Box<dyn Any>>>,
    commit: fn(&Ctx, Tx, Prepared, Option<Confirmation>) -> Result<Value>,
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
            Handler::Read(_) | Handler::LockedRead(_) => HandlerKind::Read,
            Handler::Mutate { .. } | Handler::Typed { .. } | Handler::Join | Handler::Round(_) => {
                HandlerKind::Mutate
            }
        })
    }

    /// Operations the caller's policy enables.
    pub fn available(caller: &Caller) -> Vec<&'static Operation> {
        super::contract::catalog()
            .iter()
            .filter(|o| permitted(o, caller))
            .collect()
    }

    /// The one entry point of every interface. Installs, for this call only and on this
    /// thread, the caller's cancellation token, the confirming host's secure local input (App
    /// or controlling terminal; never Web, MCP, background or batch) and the trusted adapter
    /// host that secret grants resolve destinations with.
    pub fn call(&self, caller: &Caller, method: &str, params: Value) -> Result<Value> {
        caller.cancel().check()?;
        let env = self.env.for_operation(method);
        let allowed = operation(method).is_some_and(|op| permitted(op, caller));
        let writes = allowed && Self::handler_kind(method) == Some(HandlerKind::Mutate);
        let directory = || {
            std::fs::symlink_metadata(env.paths().writer_state())
                .ok()
                .and_then(|m| unchanged::identity(&m))
        };
        let before = writes.then(directory);
        let result = super::contract::cancel::scope(caller.cancel(), || {
            serving(&env, caller, || {
                super::git::control::reading(|| {
                    handlers::with_grant_host(&env, method, || {
                        Self::run(&env, caller, method, params, |m| handlers::handler(m))
                            .map(|out| still_asking(&env, out))
                            .map_err(|e| env.adapters().explain(e))
                    })?
                })
            })
        });
        // The operation is over, whatever came of it; its result stands as it is.
        if allowed {
            retention::after(&self.env, caller, writes);
        }
        // Refresh after a write (including a sync round), so ordinary status
        // reads leave the machine untouched. A lost cache can be rebuilt later.
        if before.is_some_and(|was| was != directory()) {
            if let Ok(lock) = self.env.clone().with_lock_wait(Duration::ZERO).lock() {
                let writer = Writer::new(lock.paths());
                if writer.settled().is_ok() {
                    let _ = writer.current_receipts(Some(&lock), None);
                }
            }
        }
        result
    }

    /// Same pipeline with a handler supplied by the caller instead of the registry. For
    /// contract tests of the mutating path only; interfaces always use `call`.
    #[doc(hidden)]
    pub fn call_with(
        &self,
        caller: &Caller,
        method: &str,
        params: Value,
        handler: Handler,
    ) -> Result<Value> {
        let mut handler = Some(handler);
        caller.cancel().check()?;
        let env = self.env.for_operation(method);
        super::contract::cancel::scope(caller.cancel(), || {
            serving(&env, caller, || {
                Self::run(&env, caller, method, params, move |_| handler.take())
            })
        })
    }

    fn run(
        own: &ServiceEnv,
        caller: &Caller,
        method: &str,
        params: Value,
        mut lookup: impl FnMut(&str) -> Option<Handler>,
    ) -> Result<Value> {
        let op = operation(method).ok_or_else(|| Code::UnknownMethod.err("unknown method"))?;
        if !permitted(op, caller) {
            return Err(Code::PermissionDenied
                .err("this interface does not enable the operation")
                .details(json!({"method": op.method, "access": op.access})));
        }
        if serde_json::to_vec(&params)?.len() > INPUT_LIMIT {
            return Err(Code::InputTooLarge.err("input exceeds 1 MiB"));
        }
        refuse_confirmation_params(&params)?;
        validate(&op.input_schema, &params)?;
        if op.confirm == Confirm::Always && !caller.can_confirm() {
            return Err(Code::NeedsLocalConfirmation
                .err("this operation is only available in the Continuo App or an interactive CLI")
                .details(json!({"method": op.method})));
        }
        let handler =
            lookup(method).ok_or_else(|| super::contract::not_implemented(op.method, op.owner))?;
        // A background round that finds another operation running gives way to it, as before;
        // the next scheduled one catches up. Everyone else waits a moment.
        let at_once;
        let env = if caller.origin() == Origin::Background {
            at_once = own.clone().with_lock_wait(Duration::ZERO);
            &at_once
        } else {
            own
        };
        let source = vendor_ops::Source::default();
        let ctx = Ctx {
            env,
            caller,
            op,
            lock: None,
            confirmed: None,
            source: &source,
        };
        match handler {
            Handler::Read(read) => read(&ctx, &params),
            Handler::LockedRead(read) => {
                // Before a machine has a library there is nothing to read, and taking the lock
                // would create state for it: the handler says so itself.
                let library = state::RepoState::load(env)?.is_some();
                // Everything is read under the lock, never a part of it before waiting.
                let seen = asked_first(env, || {
                    let lock = library.then(|| env.lock()).transpose()?;
                    read(
                        &Ctx {
                            lock: lock.as_ref(),
                            ..ctx
                        },
                        &params,
                    )
                });
                env.probes().start_asking(env.guard());
                seen
            }
            Handler::Join if op.method == "repo.join" && op.confirm == Confirm::Always => {
                sync_ops::join(&ctx, &params)
            }
            Handler::Join => Err(Code::Internal.err("wrong join operation")),
            Handler::Round(run) if op.method == "sync.run" => run(&ctx, &params),
            Handler::Round(_) => Err(Code::Internal.err("wrong round operation")),
            Handler::Mutate { prepare, commit } => change(
                &ctx,
                &params,
                Change {
                    prepare,
                    ask: None,
                    commit,
                },
            ),
            Handler::Typed {
                prepare,
                ask,
                commit,
            } => change(
                &ctx,
                &params,
                Change {
                    prepare,
                    ask: Some(ask),
                    commit,
                },
            ),
        }
    }
}

/// Operations that must not run beside a sync round: they publish, rewrite unpublished history,
/// or change the remote or the confirmed recipients. They still hold the transaction lock for
/// their network part, because their steps (record, commit, push, finish) may not be entered by
/// another commit. Adding or updating a third-party skill only reads from the network, and from
/// somewhere else: its commit stays here like any other edit.
fn excludes_rounds(op: &Operation) -> bool {
    (op.access.write && op.access.network && !matches!(op.method, "vendor.add" | "vendor.update"))
        || op.method == "device.confirm_recipient"
}

/// Operations that end in a round over every landing of this machine, also those their own plan
/// says nothing about.
fn ends_in_round(op: &Operation, params: &Value) -> bool {
    match op.method {
        "local.reclaim" => params["action"] == "reclaim",
        "import.batch_commit"
        | "import.commit"
        | "layout.select"
        | "layout.set_vars"
        | "library.delete"
        | "library.encrypt"
        | "library.rename_id"
        | "library.write"
        | "local.recover"
        | "local.takeover_revert"
        | "sync.resolve"
        | "sync.unpin"
        | "vendor.add"
        | "vendor.update" => true,
        _ => false,
    }
}

/// Every look but the last finds an agent that was not asked before, and there are three whose
/// version is asked for.
const LOOKS: usize = 5;

/// What `look` finds under the lock, once it needs no version of an agent that was not asked
/// yet: until then the lock is given back, the agents are asked and it looks again. It must be
/// free of side effects besides recovery. One that keeps finding somebody to ask gives up.
fn asked_first<T>(env: &ServiceEnv, mut look: impl FnMut() -> Result<T>) -> Result<T> {
    let mut looks = 1;
    loop {
        let seen = look();
        let needed = env.probes().needed();
        if needed.is_empty() {
            return seen;
        }
        // Whatever it holds, the lock included.
        drop(seen);
        if looks == LOOKS {
            return Err(env.probes().no_answer());
        }
        looks += 1;
        env.probes().ask_anew(&needed, env.guard())?;
        super::secrets::grants::refresh();
    }
}

/// The lock to write under. The agents are asked again before it (`Probes::settle`), and under
/// it nothing is started any more: only the programs that answered are compared with what is
/// there now. One that was replaced in between is asked once more, without the lock; when that
/// happens again, nothing is written for it. The result says whether an agent the plan was made
/// for does not answer any more.
fn lock_to_write(
    ctx: &Ctx,
    params: &Value,
    confirmed: bool,
    changed: Code,
) -> Result<(TxLock, bool)> {
    let (env, probes) = (ctx.env, ctx.env.probes());
    let also = match ends_in_round(ctx.op, params) {
        true => effective_ops::agents(env),
        false => BTreeSet::new(),
    };
    let round = match excludes_rounds(ctx.op) {
        true => Some(Arc::new(env.round()?)),
        false => None,
    };
    let lock = || -> Result<TxLock> {
        let lock = env.lock()?;
        Ok(match &round {
            Some(round) => lock.with_round(round.clone()),
            None => lock,
        })
    };
    let settle = || probes.settle(env.guard(), confirmed, changed, &also);
    let mut silenced = settle()?;
    let held = lock()?;
    if probes.replaced(env.guard()).is_empty() {
        return Ok((held, silenced));
    }
    drop(held);
    silenced |= settle()?;
    let held = lock()?;
    let replaced = probes.replaced(env.guard());
    if !replaced.is_empty() {
        probes.give_up(replaced);
        if confirmed {
            return Err(probes.no_answer());
        }
        silenced = true;
    }
    Ok((held, silenced))
}

/// Prepare, confirm, ask for what has to be typed, then prepare again under the lock and commit.
fn change(ctx: &Ctx, params: &Value, change: Change) -> Result<Value> {
    let Change {
        prepare,
        ask,
        commit,
    } = change;
    let Ctx {
        env, caller, op, ..
    } = *ctx;
    // An interrupted transaction is finished (or reported) before anything is
    // planned, so no plan is ever judged against half-written bytes. Nothing is
    // created on a machine without local state.
    // The lock is never held while a person reads and answers the confirmation, or while an
    // agent is asked for its version.
    let mut early: Option<RecoveryReport> = None;
    let mut plan = || {
        asked_first(env, || {
            let lock = if env.paths().writer_state().exists() || env.paths().git_state().exists() {
                let lock = env.lock_for(op)?;
                let report = interrupted::settle(ctx, params, &lock)?;
                if report.action != Recovery::None {
                    early = Some(report);
                }
                Some(lock)
            } else {
                None
            };
            prepare(
                &Ctx {
                    lock: lock.as_ref(),
                    ..*ctx
                },
                params,
            )
        })
    };
    // A plan that needs a source of a skill says so and gives the lock back: a slow source holds
    // nobody else up. With the source at hand it is made again from the beginning.
    let prepared = match plan() {
        Err(_) if ctx.source.bring(env) => plan()?,
        planned => planned?,
    };
    let (effects, summary) = readable(env.home(), &prepared.effects, &prepared.summary);
    let confirmation: Option<Confirmation> = authorize_with(
        op.confirm,
        caller,
        &prepared.binding,
        &effects,
        &summary,
        &prepared.details,
    )
    // The App asked for this plan in an earlier call. With an agent that does not answer now,
    // the plan is another one without anything having changed.
    .map_err(|e| env.probes().or_silent(e))?;
    caller.cancel().check()?;
    // Typed after the confirmation and, like it, without the lock: nothing else on this machine
    // waits for a person. Checked again below like the confirmation itself.
    let typed = ask.map(|ask| ask(ctx, &prepared)).transpose()?;
    caller.cancel().check()?;
    // What refuses the plan after this point also throws away what was typed for it.
    let discarded = |e: Error| match (&typed, e.details.clone()) {
        (None, _) => e,
        (Some(_), details) => {
            let mut details = details.unwrap_or_else(|| json!({}));
            details["typed"] = json!("discarded");
            e.details(details)
        }
    };
    // The plan was made for the versions the agents said then. Another version now stops here,
    // also when the plan would come out the same: nobody confirmed it for that version.
    let changed = match confirmation.is_some() && typed.is_none() {
        true => Code::ConfirmationStale,
        false => Code::PlanChanged,
    };
    let write = || {
        lock_to_write(ctx, params, confirmation.is_some(), changed).map_err(|e| {
            match changed.is(&e) || Code::ProbeFailed.is(&e) {
                true => discarded(e),
                false => e,
            }
        })
    };
    let (mut lock, mut silenced) = write()?;
    let mut writer = interrupted::settle(ctx, params, &lock)?;
    // A revert was cut off meanwhile, and its round needs agents this operation never asked.
    let needed = env.probes().needed();
    if !needed.is_empty() {
        drop(lock);
        env.probes().ask_anew(&needed, env.guard())?;
        let (held, silent) = write()?;
        (lock, silenced) = (held, silenced || silent);
        let report = interrupted::settle(ctx, params, &lock)?;
        if report.action != Recovery::None {
            writer = report;
        }
    }
    if let (Recovery::None, Some(early)) = (&writer.action, early) {
        writer = early;
    }
    let again = prepare(
        &Ctx {
            lock: Some(&lock),
            confirmed: Some(&prepared),
            ..*ctx
        },
        params,
    )
    // A release that could be confirmed and cannot be made now is a changed one too.
    .map_err(
        |e| match confirmation.is_some() && super::secrets::grants::refused(&e) {
            true => {
                changed.err("确认以后，这次允许用密钥所依据的内容又变了，什么都没写，请重新预览")
            }
            false => e,
        },
    )?;
    if again.binding != prepared.binding || again.effects != prepared.effects {
        let message = if typed.is_some() {
            "输入的时候情况变了，刚才输入的内容没有保存，请重新来一次"
        } else if confirmation.is_some() {
            "确认以后情况又变了，请重新看一遍再确认"
        } else {
            "等待的时候情况变了，请重新来一次"
        };
        return Err(discarded(match silenced {
            true => env.probes().no_answer(),
            false => changed.err(message),
        }));
    }
    // Last point a cancellation is honoured. From here the transaction runs to its
    // end (or to recovery), never cut in half.
    caller.cancel().check()?;
    super::contract::cancel::uncancellable(|| {
        let tx = Tx {
            lock: &lock,
            writer,
            typed,
        };
        commit(ctx, tx, again, confirmation).map_err(|cause| put_back(env, &lock, cause))
    })
}

/// `asking`: the agents an answer for a page did not wait for.
fn still_asking(env: &ServiceEnv, mut out: Value) -> Value {
    let asking = env.probes().asking();
    if let (false, Some(out)) = (asking.is_empty(), out.as_object_mut()) {
        out.insert("asking".into(), json!(asking));
    }
    out
}

/// Effects and summary as a person reads them: paths under the home directory start with `~`.
/// The details keep every path as it is.
fn readable(home: &Path, effects: &Effects, summary: &[String]) -> (Effects, Vec<String>) {
    // Only paths are rewritten here; what may be quoted was decided where the text was made.
    let differ = Differ::new(home, Confidential::default());
    let mut effects = effects.clone();
    for effect in &mut effects.0 {
        effect.detail = differ.short(&effect.detail);
        effect.path = effect.path.as_deref().map(|p| differ.short(p));
    }
    (effects, summary.iter().map(|l| differ.short(l)).collect())
}

/// What a confirmation of this call needs around it.
fn serving<T>(env: &ServiceEnv, caller: &Caller, call: impl FnOnce() -> T) -> T {
    super::contract::owner::within(env.home(), || with_local_input(caller, call))
}

/// Install the confirming host's secure input for one call (C2 `with_local_input`).
fn with_local_input<T>(caller: &Caller, call: impl FnOnce() -> T) -> T {
    use super::contract::LocalInput;
    use std::{rc::Rc, sync::Arc};
    struct Shared(Arc<dyn LocalInput + Send + Sync>);
    impl LocalInput for Shared {
        fn retype(
            &self,
            displayed_once: &age::secrecy::SecretString,
        ) -> Result<age::secrecy::SecretString> {
            self.0.retype(displayed_once)
        }
        fn passphrase(&self) -> Result<age::secrecy::SecretString> {
            self.0.passphrase()
        }
        fn value(&self, id: &str) -> Result<super::contract::Secret> {
            self.0.value(id)
        }
    }
    match caller.local_input() {
        Some(input) => super::secrets::publish::with_local_input(Rc::new(Shared(input)), call),
        None => call(),
    }
}

/// Recover unfinished writer and Git transactions under the lock, before anything is
/// re-planned. A package without state yet has nothing to recover. An interrupted C5 takeover
/// or revert goes first: C5 finishes or rolls back its own journal (running the writer's and
/// C4's switch recovery itself) and only then restores legacy entries.
fn recover(env: &ServiceEnv, lock: &TxLock) -> Result<RecoveryReport> {
    let writer = end_writes(env, lock)?;
    // A revert that was interrupted before its round.
    if env.paths().takeover_state().exists() {
        takeover_ops::catch_up(env, lock)?;
        // An earlier tool may have written again since the last round, or be cleaned up after:
        // every write is judged by what is there now. A round says so when it cannot look.
        let _ = takeover_ops::writeback(env, lock);
    }
    Ok(writer)
}

/// Every write that stopped halfway is finished or taken back. Nothing new is started, so this
/// can also end what such a round left. One that cannot end keeps every round from starting:
/// `sync.status` says so for as long as it is open.
fn end_writes(env: &ServiceEnv, lock: &TxLock) -> Result<RecoveryReport> {
    let ended = end_each(env, lock);
    let known = Status::load(env.paths()).ok().and_then(|s| s.last_error);
    let open = known.filter(|e| e.code == Code::JournalPending.as_str());
    let now = match (&ended, open) {
        // The one that left it open also knew why.
        (Err(e), Some(open)) if open.message == e.message => return ended,
        (Err(e), _) => Err(e),
        (Ok(_), Some(_)) => Ok(&Value::Null),
        (Ok(_), None) => return ended,
    };
    // That it cannot be kept changes nothing.
    let _ = effective_ops::remember(env, lock, now);
    ended
}

fn end_each(env: &ServiceEnv, lock: &TxLock) -> Result<RecoveryReport> {
    let paths = env.paths();
    if paths.takeover_state().exists() {
        takeover_ops::recover(env, lock)?;
    }
    let writer = if paths.writer_state().exists() {
        let writer = Writer::new(paths);
        super::sync::note_stop(&writer, lock, None);
        writer.recover(lock).map_err(|e| left_open(env, e))?
    } else {
        RecoveryReport {
            journal: None,
            action: Recovery::None,
            kept: Vec::new(),
        }
    };
    if let Recovery::Blocked { paths: blocked } = &writer.action {
        let before: Vec<Value> = (Writer::new(paths).earlier(blocked)?.into_iter())
            .map(|e| {
                let mut row = json!({"path": below_home(env.home(), &e.path), "was": e.was});
                if let Some(mode) = e.mode {
                    row["mode"] = json!(format!("{mode:04o}"));
                }
                if let Some(backup) = &e.backup {
                    row["backup"] = json!(below_home(env.home(), backup));
                }
                row
            })
            .collect();
        let way = interrupted::way_out(env, lock)?;
        let mut next = format!(
            "两种办法。一是在这台电脑上处理这次中断的写入（命令行是 {way}）：这些文件留着现在的样子，那次写入的其余部分退回去。二是先另存你要的内容，再把它们改回那次写入以前的样子，权限也要一样，别的内容不行，然后再试一次。`before` 里写着以前是什么：`nothing` 是原来没有，把现在的挪走；`file` 的 `backup` 直接指向原文文件，`link` 的 `backup` 里用 `data.target` 记录原来的链接目标。在那以前什么都不会再写"
        );
        let mut details = json!({
            "journal": writer.journal,
            "paths": shown(env, blocked),
            "moved": [],
            "before": before,
        });
        if let Some(how) = not_in_place(env, &mut details)? {
            next = format!("{how}。别的文件：{next}");
        }
        details["next"] = json!(next);
        return Err(Code::JournalPending
            .err(format!(
                "上一次写入中途停了，后来 {} 又被改过，分不清该写完还是退回",
                shown(env, blocked).join("、")
            ))
            .details(details));
    }
    if paths.git_state().exists() {
        Staging::new(paths, Git::default()).recover(lock)?;
    }
    // Finish a C4 switch before preparing any new Git, import or native
    // transaction, including the compare-and-swap of a repository undo.
    if paths.writer_state().exists()
        && Writer::new(paths)
            .switch_pending()?
            .is_some_and(|s| s.kind.starts_with("sync."))
    {
        effective_ops::with_engine(env, lock, |e| e.recover()).map_err(|e| left_open(env, e))?;
    }
    Ok(writer)
}

/// Puts the directories that are not the ones an interrupted write was made in into `details`,
/// and says what to do about them.
fn not_in_place(env: &ServiceEnv, details: &mut Value) -> Result<Option<String>> {
    let writer = Writer::new(env.paths());
    let moved = writer.displaced()?;
    if moved.is_empty() {
        return Ok(None);
    }
    let moved = shown(env, &moved);
    details["moved"] = json!(moved);
    let mut how = format!(
        "{} 不是写入时的那个目录：它被挪走、换掉或者删掉了，里面有什么没法确认。先把原来的目录放回原处，再同步一次（sync.run）。再也找不回来的，在这台电脑上处理这次中断的写入（命令行是 local.recover，交接的是 local.takeover_revert），那个目录不动，其余的退回去",
        moved.join("、")
    );
    if let Some(file) = writer.places_file()? {
        details["aside"] = json!(below_home(env.home(), &file));
        how.push_str(
            "；也可以把 `aside` 这个文件挪到别的目录，再同步一次：那样只看每个位置现在的内容，再告诉你还有哪些要放回去",
        );
    }
    Ok(Some(how))
}

/// Paths as a person reads them.
fn shown(env: &ServiceEnv, paths: &[PathBuf]) -> Vec<String> {
    let show = |path: &PathBuf| below_home(env.home(), path);
    paths.iter().map(show).collect()
}

fn below_home(home: &Path, path: &Path) -> String {
    match path.strip_prefix(home) {
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}

/// `value` with every path below `home` as `~/…`.
fn shortened(home: &Path, value: Value) -> Value {
    match value {
        Value::String(text) => json!(below_home(home, Path::new(&text))),
        Value::Array(items) => items.into_iter().map(|v| shortened(home, v)).collect(),
        Value::Object(map) => map
            .into_iter()
            .map(|(key, v)| (key, shortened(home, v)))
            .collect(),
        other => other,
    }
}

/// An error about a file on this machine, which is named as `~/…`.
fn at_home(home: &Path, mut error: Error) -> Error {
    let Some(Value::String(path)) = error.details.as_mut().and_then(|d| d.get_mut("path")) else {
        return error;
    };
    let shown = below_home(home, Path::new(path.as_str()));
    error.message = error.message.replace(path.as_str(), &shown);
    *path = shown;
    error
}

/// A write that can neither be finished nor taken back for now: which files it is stuck on, and
/// how it ends. Any other error says enough itself.
fn left_open(env: &ServiceEnv, error: Error) -> Error {
    if !Code::JournalPending.is(&error) && !Code::ExternalChange.is(&error) {
        return error;
    }
    let mut details = error.details.unwrap_or_else(|| json!({}));
    details["next"] = match not_in_place(env, &mut details).unwrap_or_default() {
        Some(how) => json!(how),
        None if details["next"].is_string() => details["next"].clone(),
        None => json!(
            "再同步一次（sync.run）：先把中断的写入做完或者退回。还是不行，就先解决 `paths` 里的文件为什么退不回去：没有权限，或者被锁定了。后来改过的文件可以留着现在的样子（命令行是 local.recover，交接的是 local.takeover_revert）"
        ),
    };
    Code::JournalPending
        .err(error.message)
        .details(shortened(env.home(), details))
}

/// Refused while a write is neither finished nor taken back: some files are of one version and
/// some of the other, and none of them says so.
fn settled(env: &ServiceEnv) -> Result<()> {
    let writer = Writer::new(env.paths());
    writer.settled().map_err(|e| {
        let halfway = writer.unfinished(env.guard()).ok().flatten();
        let paths = halfway.map(|h| h.remains()).unwrap_or_default();
        left_open(env, e.details(json!({ "paths": paths })))
    })
}

/// What a failed operation left half written goes back at once, not with the next call: until
/// then agents would read some files of one version and some of the other. The error says what
/// became of it, with the files somebody else changed meanwhile, which stay as they are. Only when
/// some cannot go back either does the write stay open (`journal_pending`), and it names those. A
/// takeover puts its own batch back and is settled by now.
pub(super) fn put_back(env: &ServiceEnv, lock: &TxLock, mut cause: Error) -> Error {
    cause.details = cause.details.map(|d| shortened(env.home(), d));
    let writer = Writer::new(env.paths());
    if !env.paths().writer_state().exists() || writer.settled().is_ok() {
        return cause;
    }
    let ended = || -> Result<(bool, Vec<PathBuf>)> {
        let switch = writer.switch_pending()?;
        let report = end_writes(env, lock)?;
        let finished = match switch {
            Some(switch) => writer
                .switch_receipt(&switch.id)?
                .is_some_and(|r| r.outcome == SwitchOutcome::Completed),
            None => matches!(report.action, Recovery::Completed { .. }),
        };
        Ok((finished, report.kept))
    };
    let mut details = match &cause.details {
        Some(details) if details.is_object() => details.clone(),
        _ => json!({}),
    };
    let said = match ended() {
        Ok((false, kept)) => {
            details["rolled_back"] = json!(true);
            if kept.is_empty() {
                "写到一半停了，所有文件都退回了原样"
            } else {
                details["kept"] = shortened(env.home(), json!(kept));
                "写到一半停了，写了的都退回了原样，别处后来改过的留着没动"
            }
        }
        Ok((true, _)) => {
            details["finished"] = json!(true);
            "写到一半停了，后来已经写完；先重新看一下状态，再决定要不要重试"
        }
        Err(stuck) => {
            let mut details = stuck.details.unwrap_or_else(|| json!({}));
            details["cause"] = json!({"code": cause.code, "message": cause.message});
            let open = Code::JournalPending.err(stuck.message).details(details);
            // As in `end_writes`, now with the cause.
            let _ = effective_ops::remember(env, lock, Err(&open));
            return open;
        }
    };
    Error::new(&cause.code, format!("{said}：{}", cause.message)).details(details)
}

fn permitted(op: &Operation, caller: &Caller) -> bool {
    let policy = caller.policy();
    (!op.access.write || policy.write)
        && (!op.access.network || policy.network)
        && (!op.access.admin || policy.admin)
}

/// Wrap a result for any interface. Every string in it, keys included, passes the host
/// credential screen: whatever a parser, Git or a handler put into a message or detail, a
/// credential-shaped value never reaches an interface, a log or a terminal.
pub fn envelope(result: Result<Value>) -> Value {
    let body = match result {
        Ok(data) => {
            json!({"api_version": super::contract::api::API_VERSION, "ok": true, "data": data})
        }
        Err(error) => {
            json!({"api_version": super::contract::api::API_VERSION, "ok": false, "error": error})
        }
    };
    sanitize(body)
}

/// `value` with every string (and object key) passed through `redact`.
pub fn sanitize(value: Value) -> Value {
    use super::contract::redact::redact;
    match value {
        Value::String(text) => Value::String(redact(&text)),
        Value::Array(items) => Value::Array(items.into_iter().map(sanitize).collect()),
        Value::Object(map) => Value::Object(
            map.into_iter()
                .map(|(key, inner)| (redact(&key), sanitize(inner)))
                .collect(),
        ),
        other => other,
    }
}

/// A local confirmation can never arrive as a parameter, at any depth. The offending name is
/// not echoed.
fn refuse_confirmation_params(value: &Value) -> Result<()> {
    match value {
        Value::Object(map) => {
            for (key, inner) in map {
                let key = key.to_ascii_lowercase();
                if key.contains("confirm") || key.contains("approv") {
                    return Err(Code::InvalidParams
                        .err("local confirmation cannot be passed as a parameter"));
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
/// integers (`minimum`, `maximum`), booleans, nested closed objects, typed maps, and arrays
/// (`minItems`, `uniqueItems`, item `format`); `type: ["string", "null"]`. Adapted from the 0.7 `api::validate`.
/// Errors name only schema fields, never a caller-supplied name or value.
pub fn validate(schema: &Value, params: &Value) -> Result<()> {
    let object = params
        .as_object()
        .ok_or_else(|| Code::InvalidParams.err("parameters must be an object"))?;
    let properties = schema["properties"].as_object().expect("catalog schema");
    for required in schema["required"].as_array().expect("catalog schema") {
        let key = required.as_str().expect("catalog schema");
        if !object.contains_key(key) {
            return Err(Code::InvalidParams
                .err("a required field is missing")
                .details(json!({"field": key})));
        }
    }
    for (key, value) in object {
        let Some((known, spec)) = properties.get_key_value(key.as_str()) else {
            return Err(Code::InvalidParams
                .err("unknown field")
                .details(json!({"allowed": properties.keys().collect::<Vec<_>>()})));
        };
        if !value_ok(spec, value) {
            return Err(Code::InvalidParams
                .err("invalid value")
                .details(json!({"field": known})));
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
    if let Some(types) = spec["type"].as_array() {
        // `["string", "null"]`: a value, or none.
        return types.iter().any(|t| match t.as_str() {
            Some("null") => value.is_null(),
            Some("string") => value.as_str().is_some_and(|s| string_ok(spec, s)),
            _ => false,
        });
    }
    match spec["type"].as_str() {
        Some("string") => value.as_str().is_some_and(|s| string_ok(spec, s)),
        Some("integer") => value.as_u64().is_some_and(|n| {
            n >= spec["minimum"].as_u64().unwrap_or(0)
                && n <= spec["maximum"].as_u64().unwrap_or(u64::MAX)
        }),
        Some("boolean") => value.is_boolean(),
        Some("object") if spec["additionalProperties"].is_object() => {
            value.as_object().is_some_and(|map| {
                map.iter().all(|(k, v)| {
                    string_ok(&spec["propertyNames"], k)
                        && value_ok(&spec["additionalProperties"], v)
                })
            })
        }
        Some("object") => validate(spec, value).is_ok(),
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

#[cfg(test)]
mod tests {
    use super::*;

    /// An agent that has to be asked is asked once and looked at again. A look that never has
    /// what it needs ends with who did not answer, not by going on for ever.
    #[cfg(unix)]
    #[test]
    fn a_look_that_always_finds_somebody_to_ask_gives_up() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap();
        let program = home.join(".local/bin/hermes");
        std::fs::create_dir_all(program.parent().unwrap()).unwrap();
        std::fs::write(&program, "#!/bin/sh\necho 'Hermes Agent v0.22.5'\n").unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).unwrap();
        let env = ServiceEnv::new(home.clone(), LegacyDirs::new(&home, None)).unwrap();
        let looks = |again: bool| {
            let (env, mut looks) = (env.for_operation("library.write"), 0);
            let seen = asked_first(&env, || {
                looks += 1;
                if again && looks > 1 {
                    env.probes().forget("hermes");
                }
                env.probes().ask("hermes", env.guard());
                Ok(env.probes().silence())
            });
            (looks, seen)
        };
        let (count, seen) = looks(false);
        assert_eq!((count, seen.unwrap().len()), (2, 0));
        let (count, seen) = looks(true);
        let e = seen.unwrap_err();
        assert_eq!((count, e.code.as_str()), (LOOKS, "probe_failed"));
        assert_eq!(e.details.unwrap()["agents"], json!({"hermes": "unasked"}));
    }

    /// Everything that writes and uses the network is listed, so a new operation has to be
    /// judged: does it publish, or touch what a sync round relies on?
    #[test]
    fn who_may_not_run_beside_a_sync_round() {
        let excluded: Vec<_> = super::super::contract::catalog::catalog()
            .iter()
            .filter(|op| excludes_rounds(op))
            .map(|op| op.method)
            .collect();
        assert_eq!(
            excluded,
            [
                "repo.join",
                "repo.remote",
                "library.encrypt",
                "import.batch_commit",
                "sync.repair",
                "sync.rebuild",
                "sync.run",
                "sync.resolve",
                "secret.forget",
                "secret.publish",
                "device.request",
                "device.approve",
                "device.confirm_recipient",
                "device.revoke",
                "recovery.create"
            ]
        );
    }
}

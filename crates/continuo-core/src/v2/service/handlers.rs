//! Handler registry (服务注册表). A0 registered the two catalog-only system operations, A6 the
//! batch-1 handlers (sibling files `repo_ops`, `import_ops`, `native_ops`); afterwards only the
//! integrator edits this table. Anything not listed answers `not_implemented` without side effects.
//! D1 registered the batch-2 handlers: B1 `compose.preview`, B2 `layout.*`, B8 `local.status` and
//! `local.reclaim`, and C2's secret and device operations. C3's `secret.grant` stays unregistered
//! until C4 freezes executable changes in the active tree (docs/m1-interfaces.md §6, N1).
use super::{
    adapter_ops, batch_ops, drift_ops, effective_ops, entry_ops,
    history_view::connection,
    import_ops, interrupted, leaving, library_ops, native_ops, receipts,
    releases::Releases,
    repo_ops, round_ops,
    state::{active, held_back, trusted_staging},
    sync_ops, takeover_ops, targets, vars_ops, Ctx, Prepared, Service, ServiceEnv, Tx,
};
use crate::{
    v2::{
        contract::{
            api::{Describe, OperationView, Version, API_VERSION},
            sha256_hex, Confirmation,
        },
        effective::Ledger,
        effects::{self as fx, Slot},
        secrets::{grants, publish},
        writer::Writer,
    },
    Result,
};
use serde_json::{json, Value};
use std::{
    any::Any,
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

pub enum Handler {
    /// Isolated fetch, local remote approval, then a separate checked-out tree approval.
    Join,
    /// `sync.run`: takes and releases the locks itself, so the network never holds the
    /// transaction lock. Never confirms.
    Round(fn(&Ctx, &Value) -> Result<Value>),
    /// No persistent side effects at all (no files, locks, Git or network writes).
    Read(fn(&Ctx, &Value) -> Result<Value>),
    /// A read that needs the transaction lock (receipts, the effective ledger, an export of
    /// `main`). The service takes it before the handler reads anything and passes it in `Ctx`.
    LockedRead(fn(&Ctx, &Value) -> Result<Value>),
    /// `prepare` must be free of side effects and compute the real plan, including the
    /// effects it derives from the final diff. The service runs it twice: before `authorize`
    /// and again under the lock after recovery, and refuses when the two differ. `commit`
    /// receives the second result and the held lock, and must not take the lock again.
    Mutate {
        prepare: fn(&Ctx, &Value) -> Result<Prepared>,
        commit: fn(&Ctx, Tx, Prepared, Option<Confirmation>) -> Result<Value>,
    },
    /// A `Mutate` whose plan also needs something typed on this machine (a secret value, a
    /// recovery passphrase). `ask` runs after the confirmation, without the lock, because a
    /// person may take minutes; what it returns reaches `commit` as `Tx::typed`, in memory only,
    /// and is dropped (zeroed) when anything changed meanwhile.
    Typed {
        prepare: fn(&Ctx, &Value) -> Result<Prepared>,
        ask: fn(&Ctx, &Prepared) -> Result<Box<dyn Any>>,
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
        "sync.remove_path_backup" => Handler::Mutate {
            prepare: sync_ops::backup_prepare,
            commit: sync_ops::backup_commit,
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
        "local.plan" => Handler::LockedRead(native_ops::plan),
        "local.apply" => Handler::Mutate {
            prepare: native_ops::apply_prepare,
            commit: native_ops::apply_commit,
        },
        "local.receipts" => Handler::Read(receipts::receipts),
        "local.rollback_preview" => Handler::LockedRead(native_ops::rollback_preview),
        "local.rollback" => Handler::Mutate {
            prepare: native_ops::rollback_prepare,
            commit: native_ops::rollback_commit,
        },
        "local.recover_preview" => Handler::LockedRead(interrupted::preview),
        "local.recover" => Handler::Mutate {
            prepare: interrupted::prepare,
            commit: interrupted::commit,
        },
        "sync.status" => Handler::Read(repo_ops::status),
        "sync.check" => Handler::Read(repo_ops::check),
        "sync.resolve" => Handler::Mutate {
            prepare: repo_ops::resolve_prepare,
            commit: repo_ops::resolve_commit,
        },
        "sync.unpin" | "sync.acknowledge" => Handler::Mutate {
            prepare: effective_ops::release_prepare,
            commit: effective_ops::release_commit,
        },
        "sync.run" => Handler::Round(round_ops::run),
        "sync.held" => Handler::LockedRead(effective_ops::held),
        "sync.decide" => Handler::Mutate {
            prepare: effective_ops::decide_prepare,
            commit: effective_ops::decide_commit,
        },
        "sync.undo_apply" => Handler::Mutate {
            prepare: effective_ops::undo_prepare,
            commit: effective_ops::undo_commit,
        },
        "library.list" => Handler::LockedRead(entry_ops::list),
        "library.read" => Handler::LockedRead(entry_ops::read),
        "library.preview" => Handler::LockedRead(entry_ops::preview),
        "library.write" => Handler::Mutate {
            prepare: entry_ops::write_prepare,
            commit: entry_ops::commit,
        },
        "library.delete" => Handler::Mutate {
            prepare: entry_ops::delete_prepare,
            commit: entry_ops::commit,
        },
        "library.rename_id" => Handler::Mutate {
            prepare: entry_ops::rename_prepare,
            commit: entry_ops::commit,
        },
        "vendor.preview_add" => Handler::Read(entry_ops::add_preview),
        "vendor.add" => Handler::Mutate {
            prepare: entry_ops::add_prepare,
            commit: entry_ops::commit,
        },
        "vendor.preview_update" => Handler::Read(entry_ops::update_preview),
        "vendor.update" => Handler::Mutate {
            prepare: entry_ops::update_prepare,
            commit: entry_ops::commit,
        },
        "adapter.list" => Handler::LockedRead(adapter_ops::list),
        "compose.preview" => Handler::LockedRead(library_ops::compose_preview),
        "layout.list" => Handler::LockedRead(library_ops::layout_list),
        "layout.vars" => Handler::LockedRead(vars_ops::list),
        "layout.preview_vars" => Handler::LockedRead(vars_ops::preview),
        "layout.set_vars" => Handler::Mutate {
            prepare: vars_ops::set_prepare,
            commit: vars_ops::set_commit,
        },
        "layout.preview_switch" => Handler::LockedRead(library_ops::preview_switch),
        "layout.select" => Handler::Mutate {
            prepare: library_ops::select_prepare,
            commit: library_ops::select_commit,
        },
        "local.status" => Handler::LockedRead(drift_ops::status),
        "local.reclaim_preview" => Handler::LockedRead(drift_ops::reclaim_preview),
        "local.reclaim" => Handler::Mutate {
            prepare: drift_ops::reclaim_prepare,
            commit: drift_ops::reclaim_commit,
        },
        "local.takeover_preview" => Handler::LockedRead(takeover_ops::preview),
        "local.takeover" => Handler::Mutate {
            prepare: takeover_ops::takeover_prepare,
            commit: takeover_ops::takeover_commit,
        },
        "local.takeover_revert_preview" => Handler::LockedRead(takeover_ops::revert_preview),
        "local.takeover_revert" => Handler::Mutate {
            prepare: takeover_ops::revert_prepare,
            commit: takeover_ops::revert_commit,
        },
        // N1 is closed by C4: a connection that loads library code indirectly is frozen
        // whenever that code changes, until this machine confirms (docs/m1-interfaces.md §6).
        "secret.grant" => grants::handler(),
        "secret.grant_again" => grants::again::handler(),
        "secret.revoke" => grants::revoke::handler(),
        "secret.list" => Handler::Read(secret_list),
        "library.encrypt" => Handler::Mutate {
            prepare: publish::prepare,
            commit: library_ops::encrypt_commit,
        },
        other => return publish::handler(other),
    })
}

/// Run `call` with the trusted adapter host C3 resolves secret destinations with: the built-in
/// adapters and the version probed for every target of the approved layout on this machine.
/// Operations that read grants get it: `secret.grant`, `local.rollback` and the reads that show
/// what it would do (`grants::rollback_plan`) and every C4 round (`sync.run`, `sync.decide`, `sync.undo_apply`
/// and the library edits ask `grants::inspect` before a connection with a credential moves). The host never comes
/// from request parameters or the synced repository.
///
/// Programs and native variable names come from `<config>/programs.toml`, a machine-local file
/// the person edits (see `local_programs`). A mapping only says which local file a command
/// name means; C3 binds that file's path and digest into the grant, so changing the mapping or
/// the program makes the grant pending again until it is confirmed on this machine.
///
/// Mappings and versions are read when they are first needed under a lock, not here: this
/// machine's files may change while a person confirms or a remote answers (`grants::refresh`).
/// Here an unreadable `programs.toml` is only refused before anything is asked.
pub(super) fn with_grant_host<T>(
    env: &ServiceEnv,
    method: &str,
    call: impl FnOnce() -> Result<T>,
) -> Result<Result<T>> {
    if !matches!(
        method,
        "secret.grant"
            | "secret.grant_again"
            | "local.receipts"
            | "local.rollback_preview"
            | "local.rollback"
            | "sync.run"
            | "sync.resolve"
            | "sync.decide"
            | "sync.undo_apply"
            | "library.write"
            | "library.delete"
            | "library.rename_id"
            | "vendor.add"
            | "vendor.update"
    ) {
        return Ok(call());
    }
    local_programs(env)?;
    let env = env.clone();
    Ok(grants::with_host_from(move || grant_host(&env), call))
}

/// What applying the landings `opening` writes of the secrets that were released for them.
pub(super) fn due(env: &ServiceEnv, opening: &BTreeSet<String>) -> Result<Option<grants::Due>> {
    match grants::waits(env, opening) {
        true => with_grant_host(env, "secret.grant", || grants::due(env, opening))?,
        false => Ok(None),
    }
}

fn grant_host(env: &ServiceEnv) -> Result<Rc<grants::Host>> {
    let mut host = grants::Host::new(env.adapters());
    (host.programs, host.variables, host.mapping) = local_programs(env)?;
    host.versions = probed_versions(env).unwrap_or_default();
    Ok(Rc::new(host))
}

type Programs = BTreeMap<(String, String), std::path::PathBuf>;
type Variables = BTreeMap<(String, String), String>;

/// `<config>/programs.toml`, never synced:
///
/// ```toml
/// [programs.desk]                       # landing (target) ID
/// fold-mcp = "/opt/fold/bin/fold-mcp"   # stdio command name -> absolute executable
///
/// [variables.desk]
/// paper-token = "PAPER_TOKEN"           # secret ID -> native variable already provisioned
/// ```
///
/// With the digest of the file they come from.
fn local_programs(env: &ServiceEnv) -> Result<(Programs, Variables, Option<String>)> {
    use crate::v2::contract::error::Code;
    #[derive(serde::Deserialize, Default)]
    #[serde(deny_unknown_fields, default)]
    struct File {
        programs: BTreeMap<String, BTreeMap<String, std::path::PathBuf>>,
        variables: BTreeMap<String, BTreeMap<String, String>>,
    }
    let Some(text) = env.programs()? else {
        return Ok(Default::default());
    };
    let file: File = toml::from_str(&text).map_err(|_| {
        Code::InvalidFormat.err(
            "programs.toml is unreadable: only [programs.<target>] and [variables.<target>] tables",
        )
    })?;
    let mut programs = Programs::new();
    for (target, map) in file.programs {
        for (command, program) in map {
            if !program.is_absolute() || command.is_empty() || command.contains('/') {
                return Err(Code::InvalidFormat
                    .err("programs.toml: map a bare command name to an absolute executable path"));
            }
            programs.insert((target.clone(), command), program);
        }
    }
    let mut variables = Variables::new();
    for (target, map) in file.variables {
        for (secret, name) in map {
            let valid = name
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
            if !valid {
                return Err(Code::InvalidFormat
                    .err("programs.toml: a variable name is letters, digits and underscores"));
            }
            variables.insert((target.clone(), secret), name);
        }
    }
    Ok((programs, variables, Some(sha256_hex(text.as_bytes()))))
}

/// `secret.list` with `uses`: which connection of which target takes which secret, from what is
/// live or frozen on this machine, `with` which other landings read the same place (one release
/// is for all of them), and `manual_steps` what to do where a release does not count any more.
/// `beside`: agents that read it too through a link of their own, in words, and `newcomers`
/// those the release does not count for. `why`: what to do about the file before anything can be
/// released into it. `again` are the places `secret.grant_again` releases together, `alone` those
/// that lapsed and have to be asked about one by one. IDs, paths and line numbers only.
fn secret_list(ctx: &Ctx, params: &Value) -> Result<Value> {
    let mut out = publish::list(ctx, params)?;
    // A write that was cut off may have left the ledger half done: every use says so then.
    let ledger = match effective_ops::ledger(ctx.env) {
        Err(e) => match Writer::new(ctx.env.paths()).settled() {
            Err(cut) => Ledger::unfinished(ctx.env.paths()).map_err(|_| cut)?,
            Ok(()) => return Err(e),
        },
        ledger => ledger?,
    };
    let mut uses = BTreeMap::new();
    for (target, landing) in &ledger.landings {
        for m in &landing.target.mcp {
            for id in fx::secret_ids(&m.fields) {
                uses.insert((target.clone(), m.id.clone(), id), false);
            }
        }
    }
    // A frozen connection cannot take a secret before it is accepted.
    if let Some(commit) = &ledger.applied {
        let staging = trusted_staging(ctx.env, &active(ctx.env)?.state);
        for h in ledger.held.iter().filter(|h| h.key.slot == Slot::Mcp) {
            if h.candidate.is_none() {
                continue;
            }
            for id in fx::secret_ids(&connection(&staging, commit, &h.key.id)?) {
                let key = (h.key.target.clone(), h.key.id.clone(), id);
                uses.entry(key).or_insert(true);
            }
        }
    }
    out["sync_first"] = json!(false);
    let show = |out: &mut Value, rows: grants::again::Rows| {
        out["again"] = json!(rows.again);
        out["alone"] = json!(rows.alone);
        out["first"] = json!(rows.first);
    };
    show(&mut out, grants::again::Rows::default());
    let published = out["published"]
        .as_array()
        .is_some_and(|ids| !ids.is_empty());
    if uses.is_empty() && ledger.nothing_released() && !published {
        out["uses"] = json!([]);
        return Ok(out);
    }
    // Who else reads each connection where it is written.
    let owned = Writer::new(ctx.env.paths()).ownership()?;
    let readers = grants::Readers::live(&ctx.env.adapters(), &ledger);
    let mut with: BTreeMap<(&String, &str), BTreeSet<String>> = BTreeMap::new();
    let all = owned
        .iter()
        .flat_map(|(p, all)| all.iter().map(move |f| (p, f)));
    for (path, f) in all.filter(|(_, f)| f.sha256.is_some()) {
        let Some(entry) = grants::server(f) else {
            continue;
        };
        for target in &f.readers {
            let all = with.entry((target, entry)).or_default();
            all.extend(readers.of(path, Some(f)));
            all.remove(target);
        }
    }
    let releases = Releases::load(ctx.env, &ledger)?;
    // What such a landing has on record is from before: the library says what it takes.
    uses.retain(|(target, _, _), frozen| *frozen || !releases.asleep(target));
    uses.extend(releases.ahead().map(|key| (key.clone(), false)));
    for key in releases.over() {
        uses.entry(key.clone()).or_insert(false);
    }
    let rows = uses.iter().filter(|(key, _)| !releases.gone(key));
    let rows = rows.map(|(key, frozen)| {
        let (target, entry, id) = key;
        let (status, steps) = releases.status(key, *frozen);
        let about = releases.about(key, *frozen);
        let ahead = about.as_ref().and_then(|s| s.with.clone());
        let beside = |of: fn(&grants::Use) -> &BTreeSet<String>| about.as_ref().map(of);
        json!({
            "id": id,
            "with": ahead.unwrap_or_else(|| {
                with.get(&(target, entry.as_str())).cloned().unwrap_or_default()
            }),
            "beside": beside(|s| &s.beside),
            "newcomers": beside(|s| &s.newcomers),
            "why": about.as_ref().and_then(|s| s.why.as_ref()),
            "program": about.as_ref().and_then(|s| s.program.as_ref()),
            "target": target,
            "entry": entry,
            "status": status,
            "manual_steps": steps,
        })
    });
    out["uses"] = rows.collect();
    show(&mut out, releases.lapsed());
    out["sync_first"] = json!(releases.sync_first());
    if releases.library_behind() {
        // No sync moves a folder that is kept where it is: what does is said instead.
        match held_back(ctx.env, &active(ctx.env)?.state)? {
            Some(back) => {
                let links = leaving::holding(ctx.env, &back).unwrap_or_default();
                let meanwhile = "在那以前，没法核对本机的密钥使用许可，也不能允许连接用密钥";
                out["held_back"] = back.told(ctx.env, &links, meanwhile);
            }
            None => out["sync_first"] = json!(true),
        }
    }
    Ok(out)
}

fn probed_versions(env: &ServiceEnv) -> Result<BTreeMap<String, String>> {
    // While C4 holds the worktree back, the live landings carry the versions (review B N2).
    if let Some(live) = targets::Live::load(env)? {
        return Ok(live
            .back
            .ledger
            .landings
            .values()
            .filter_map(|l| Some((l.target.id.clone(), l.instance.version.clone()?)))
            .collect());
    }
    let approved = targets::Approved::load(env)?;
    let view = approved.opened(env)?;
    let expansion = approved.expansion(env, &view)?;
    let (resolved, _) = targets::resolve_all(env, &view, &expansion);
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
        owner_auth: crate::v2::contract::owner::mode().into(),
    })?)
}

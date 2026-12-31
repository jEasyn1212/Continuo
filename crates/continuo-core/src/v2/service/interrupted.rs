//! A write to the agents' files that was interrupted (`local.recover_preview`, `local.recover`).
//!
//! The next change on this machine finishes or undoes it by itself, unless somebody else changed
//! one of its files meanwhile: then nothing is touched until the person has seen what is written,
//! what is not and what was changed. `local.recover` takes back what the write did and leaves
//! what somebody else changed; a file left that way is a hand edit like any other. A takeover or
//! its revert is decided with its batch, in `local.takeover_revert`, which does the same first.
use super::{
    below_home, recover,
    repo_ops::{downcast, text},
    state::RepoState,
    takeover_ops, Ctx, Git, Prepared, ServiceEnv, Tx,
};
use crate::{
    v2::{
        adapter::transforms,
        contract::{
            digest_json, error::Code, Confirmation, ConfirmationBinding, Effects, Recovery,
            RecoveryReport, TxLock,
        },
        git::publish::Staging,
        sync::note_stop,
        takeover::{
            store::{load_state, state_file},
            JournalKind,
        },
        writer::{Found, Unfinished, Writer},
    },
    Error, Result,
};
use serde_json::{json, Value};
use std::{path::PathBuf, time::Duration};

/// The interrupted write of this machine.
struct Interrupted {
    /// What it was, as an operation.
    method: String,
    halfway: Unfinished,
}

enum Look {
    Nothing,
    /// A batch only `local.takeover_revert` goes on with.
    Batch(String),
    Write(Interrupted),
}

fn look(env: &ServiceEnv, lock: &TxLock) -> Result<Look> {
    if let Some(batch) = takeover_ops::unsettled(env, lock)? {
        return Ok(Look::Batch(batch));
    }
    let writer = Writer::new(env.paths());
    let halfway = writer.unfinished(env.guard())?;
    let switch = writer.switch_pending()?;
    let pending = load_state(env.paths())?.pending;
    // Without a journal of its own, only the records around the write are left to close.
    let mut nothing_written = Unfinished::default();
    nothing_written.complete = true;
    if halfway.is_none() && switch.is_none() && pending.is_none() {
        return Ok(Look::Nothing);
    }
    let reverts = halfway.as_ref().is_some_and(|h| h.reverts.is_some());
    let method = match (switch, pending) {
        (Some(switch), _) => switch.kind,
        (None, Some(journal)) => method_of(journal.kind).into(),
        (None, None) if reverts => "local.rollback".into(),
        (None, None) => "local.apply".into(),
    };
    Ok(Look::Write(Interrupted {
        method,
        halfway: halfway.unwrap_or(nothing_written),
    }))
}

fn method_of(kind: JournalKind) -> &'static str {
    match kind {
        JournalKind::Takeover => "local.takeover",
        JournalKind::Revert => "local.takeover_revert",
    }
}

/// The service's lock, or a short one of its own; a machine without a library has no write to
/// look for, and taking the lock would create state for it.
fn locked<T>(ctx: &Ctx, f: impl FnOnce(&TxLock) -> Result<T>) -> Result<T> {
    match ctx.lock {
        Some(lock) => f(lock),
        None if RepoState::load(ctx.env)?.is_none() => {
            Err(Code::NotFound.err("initialize the library first"))
        }
        None => f(&ctx.env.lock()?),
    }
}

/// How a person gets past the interrupted write.
pub(super) fn way_out(env: &ServiceEnv, lock: &TxLock) -> Result<&'static str> {
    Ok(match look(env, lock)? {
        Look::Batch(_) => "local.takeover_revert",
        _ => "local.recover",
    })
}

/// Before an operation plans anything, an interrupted write is finished or undone. The two that
/// decide about one show the person what it left first, and only take its scratch files away.
pub(super) fn settle(ctx: &Ctx, params: &Value, lock: &TxLock) -> Result<RecoveryReport> {
    let env = ctx.env;
    let decides = match ctx.op.method {
        "local.recover" => true,
        "local.takeover_revert" => {
            let batch = takeover_ops::unsettled(env, lock)?;
            let halfway = Writer::new(env.paths()).unfinished(env.guard())?;
            batch.as_deref() == text(params, "batch")
                && halfway.is_some_and(|h| !h.unknown.is_empty())
        }
        _ => false,
    };
    if !decides {
        return recover(env, lock);
    }
    if env.paths().git_state().exists() {
        Staging::new(env.paths(), Git::default()).recover(lock)?;
    }
    Ok(RecoveryReport {
        journal: None,
        action: Recovery::None,
        kept: Vec::new(),
    })
}

/// `local.status` says that there is one, and what it was.
pub(super) fn status(env: &ServiceEnv, lock: &TxLock) -> Result<Option<Value>> {
    Ok(match look(env, lock)? {
        Look::Write(write) => Some(row(&write.method, write.halfway.unknown.len())),
        _ => None,
    })
}

/// The same for `sync.status`, as fields of its answer. That is given even when the records of
/// the write cannot be read: then it says which file it is, and what a person does about it.
pub(super) fn overview(env: &ServiceEnv, out: &mut Value) {
    match seen(env) {
        Ok(None) => {}
        Ok(Some(write)) => out["interrupted"] = write,
        Err(e) => out["damaged"] = unreadable(env, &e),
    }
}

fn unreadable(env: &ServiceEnv, e: &Error) -> Value {
    let named = |file: &PathBuf| below_home(env.home(), file);
    if load_state(env.paths()).is_err() {
        let file = named(&state_file(env.paths()));
        return json!({
            "message": format!("这台电脑的交接记录读不了：{file}。能读到它以前，不会再往 agent 的文件里写新内容"),
            "file": file,
            "next": "先看它的权限，应该只有你自己能读写（chmod 600）。内容坏了的，从备份放回这个文件。没有备份，就把它移到别的文件夹，再重新交给 Continuo",
        });
    }
    let Some(file) = Writer::new(env.paths()).damaged() else {
        return json!({
            "message": format!("上一次写入停在半路，现在看不出写到了哪里：{}", e.message),
            "file": null,
            "next": "照上面说的处理好，再同步一次",
        });
    };
    let file = named(&file);
    json!({
        "message": format!("上一次写入停在半路，它的记录读不了：{file}。它读得了以前，不会再往 agent 的文件里写新内容"),
        "file": file,
        "next": "从备份放回这个文件，再同步一次。没有备份就先留着它，不要删：写到一半的文件原来是什么样，记在它和同一个文件夹的备份里",
    })
}

/// This one waits for nobody: whoever has the lock may be writing just now, and that write is no
/// interrupted one. A takeover or a revert that is not through is in here as well;
/// `local.status` has more about it (`takeover.revert_incomplete`).
fn seen(env: &ServiceEnv) -> Result<Option<Value>> {
    let state = load_state(env.paths())?;
    if Writer::new(env.paths()).settled().is_ok()
        && state.pending.is_none()
        && state.revert_incomplete.is_none()
    {
        return Ok(None);
    }
    let lock = match TxLock::acquire_within(env.guard(), env.paths(), Duration::ZERO) {
        Err(e) if e.code == Code::Busy.as_str() => return Ok(None),
        lock => lock?,
    };
    if let Some(open) = takeover_ops::cut_off(env, &lock)? {
        let pending = load_state(env.paths())?.pending;
        let method = method_of(pending.map_or(JournalKind::Revert, |p| p.kind));
        return Ok(Some(row(method, open.paths.len())));
    }
    status(env, &lock)
}

fn row(method: &str, changed: usize) -> Value {
    json!({ "method": method, "changed": changed })
}

/// Files in plan order, without what is below one that stays and without Continuo's own records.
fn files(env: &ServiceEnv, halfway: &Unfinished) -> Vec<Value> {
    let own = env.paths().config_dir();
    let stays: Vec<&PathBuf> = (halfway.nodes.iter())
        .filter(|(_, found)| *found == Found::Changed)
        .map(|(path, _)| path)
        .chain(&halfway.unknown)
        .collect();
    let mut rows: Vec<(&PathBuf, Found)> = halfway
        .nodes
        .iter()
        .map(|(path, found)| (path, *found))
        .collect();
    for path in &halfway.unknown {
        if !rows.iter().any(|(known, _)| *known == path) {
            rows.push((path, Found::Changed));
        }
    }
    let below = |path: &PathBuf| {
        let mut above = path.ancestors().skip(1);
        above.any(|dir| stays.iter().any(|stay| stay.as_path() == dir))
    };
    rows.into_iter()
        .filter(|(path, found)| {
            !below(path) && (*found == Found::Changed || !path.starts_with(own))
        })
        .map(|(path, found)| {
            json!({
                "path": path,
                "state": match found {
                    Found::Before => "not_written",
                    Found::Written => "written",
                    Found::Changed => "changed",
                },
            })
        })
        .collect()
}

struct Plan {
    prepared: Prepared,
    write: Interrupted,
}

fn plan(ctx: &Ctx, write: Interrupted) -> Result<Plan> {
    let writer = Writer::new(ctx.env.paths());
    let halfway = &write.halfway;
    let effects = match halfway.back.changes.is_empty() {
        true => Effects::none(),
        false => transforms::derive_effects(&halfway.back, &writer.ownership()?),
    };
    let rows = files(ctx.env, halfway);
    let count = |state: &str| rows.iter().filter(|r| r["state"] == state).count();
    let mut summary = vec![match (halfway.complete, count("written")) {
        (true, 0) => "上次写入中断了，没有写到一半的文件：把记录收好".to_owned(),
        (true, _) => "上次写入已经写完，只差最后的记录：补上记录，不改文件".to_owned(),
        (false, 0) => "上次写入中断了，还没有写任何文件：把它收掉".to_owned(),
        (false, n) => format!("上次写入中断了：把已经写了的 {n} 处恢复成写入以前的样子"),
    }];
    if count("changed") > 0 {
        summary.push(format!(
            "{} 处被别的程序改过，按现在的样子留着，不动",
            count("changed")
        ));
    }
    let now: Vec<_> = (halfway.nodes.iter().map(|(path, _)| path))
        .chain(&halfway.unknown)
        .map(|path| (path, writer.node_digest(path).ok().flatten()))
        .collect();
    let scope = rows.iter().map(|r| {
        let word = |key: &str| r[key].as_str().unwrap_or_default().to_owned();
        format!("{}:{}", word("state"), word("path"))
    });
    let binding = ConfirmationBinding::new(
        "local.recover",
        scope.collect(),
        digest_json(&now)?,
        halfway.id.clone(),
        digest_json(&(&write.method, halfway.complete, halfway.back.digest()?))?,
    );
    let details = rows.iter().map(|r| {
        let path = r["path"].as_str().unwrap_or_default();
        match r["state"].as_str() {
            Some("written") if halfway.complete => format!("已经写好 {path}"),
            Some("written") => format!("恢复 {path}"),
            Some("changed") => format!("留着 {path}"),
            _ => format!("没有写过 {path}"),
        }
    });
    Ok(Plan {
        prepared: Prepared {
            binding,
            effects,
            summary,
            details: details.collect(),
            state: Box::new(()),
        },
        write,
    })
}

/// `local.recover_preview`: what the interrupted write did, did not do, and met.
pub(super) fn preview(ctx: &Ctx, _: &Value) -> Result<Value> {
    let write = match locked(ctx, |lock| look(ctx.env, lock))? {
        Look::Nothing => return Ok(json!({"files": []})),
        Look::Batch(batch) => {
            let mut out = locked(ctx, |lock| takeover_ops::way_out(ctx.env, lock, &batch))?;
            out["files"] = json!([]);
            return Ok(out);
        }
        Look::Write(write) => write,
    };
    let Plan { prepared, write } = plan(ctx, write)?;
    Ok(json!({
        "method": write.method,
        "complete": write.halfway.complete,
        "files": files(ctx.env, &write.halfway),
        "moved": write.halfway.moved,
        "plan": prepared.binding.digest()?,
        "effects": prepared.effects,
        "summary": prepared.summary,
    }))
}

pub(super) fn prepare(ctx: &Ctx, params: &Value) -> Result<Prepared> {
    let run = |lock: &TxLock| match look(ctx.env, lock)? {
        Look::Nothing => Err(Code::NotFound.err("no write was interrupted on this machine")),
        Look::Batch(batch) => Err(Code::Blocked
            .err("the interrupted write belongs to a takeover, which is given back as a whole")
            .details(takeover_ops::way_out(ctx.env, lock, &batch)?)),
        Look::Write(write) => plan(ctx, write),
    };
    let Plan {
        mut prepared,
        write,
    } = locked(ctx, run)?;
    if text(params, "plan").is_some_and(|p| prepared.binding.digest().ok().as_deref() != Some(p)) {
        return Err(Code::PlanChanged.err("files changed since the preview; preview again"));
    }
    prepared.state = Box::new(write);
    Ok(prepared)
}

pub(super) fn commit(
    ctx: &Ctx,
    tx: Tx,
    prepared: Prepared,
    _: Option<Confirmation>,
) -> Result<Value> {
    let write: Interrupted = downcast(prepared)?;
    let writer = Writer::new(ctx.env.paths());
    // Where a round stopped is not to be seen any more once its files are back.
    note_stop(&writer, &tx.lock, None);
    let report = writer.recover_keeping(&tx.lock)?;
    // The rest of what it belonged to: a sync round, a takeover.
    recover(ctx.env, &tx.lock)?;
    let restored: Vec<PathBuf> = match report.action {
        Recovery::RolledBack => write
            .halfway
            .back
            .changes
            .into_iter()
            .map(|c| c.path)
            .filter(|path| !path.starts_with(ctx.env.paths().config_dir()))
            .collect(),
        _ => Vec::new(),
    };
    Ok(json!({
        "method": write.method,
        "finished": matches!(report.action, Recovery::Completed { .. }),
        "restored": restored,
        "kept": report.kept,
    }))
}

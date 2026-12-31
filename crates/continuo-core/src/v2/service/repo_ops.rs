//! `repo.init`, and the parts of a sync that `sync.run` (`round_ops`) and `sync.resolve` share.
use super::{
    round_ops::{with, UNANSWERED},
    state::{
        active, check_commit_identity, checked, expand_path, pending_import, read_pending,
        remote_dir, staging, trusted_staging, Active, Pending, RemoteState, RepoState,
        DEFAULT_LAYOUT,
    },
    Ctx, Prepared, Tx,
};
use crate::{
    format_v1,
    v2::{
        contract::{
            api::{Init, SyncRun},
            digest_json,
            error::Code,
            redact::redact,
            Confirmation, ConfirmationBinding, EffectKind, Effects, TxLock,
        },
        effective::status::Status,
        effects::AutoApply,
        git::publish::{
            check_remote_url, local_remote_path, unanswered, Incoming, SetName, Side, Staging,
        },
        library::Library,
        secrets::grants::{Publication, PublicationState},
        secrets::publish::{is_damaged, unfinished, Vault},
        sync,
    },
    Result,
};
use serde_json::{json, Value};
use std::{collections::BTreeMap, fs, io::ErrorKind, path::PathBuf};

/// ID of the common set of a new library.
const COMMON: &str = "common";

pub(super) fn text<'a>(params: &'a Value, key: &str) -> Option<&'a str> {
    params.get(key).and_then(Value::as_str)
}

pub(super) fn downcast<T: 'static>(prepared: Prepared) -> Result<T> {
    prepared
        .state
        .downcast::<T>()
        .map(|b| *b)
        .map_err(|_| Code::Internal.err("prepared state of another operation"))
}

/// Path of a remote batch 1 accepts: an existing local bare repository, as an absolute path or
/// `file://` URL. Anything else waits for C1's privacy check (`blocked`).
fn local_bare(ctx: &Ctx, url: &str) -> Result<PathBuf> {
    let raw = url.strip_prefix("file://").unwrap_or(url);
    if !raw.starts_with('/') {
        return Err(Code::Blocked.err(
            "this release only pushes to a local bare repository; other remotes need the privacy check of a later release",
        ));
    }
    let path = expand_path(ctx.env, raw)?;
    checked(ctx.env, &path)?;
    let bare =
        path.join("HEAD").is_file() && path.join("objects").is_dir() && path.join("refs").is_dir();
    if !bare {
        return Err(Code::NotFound.err("the remote is not an existing bare repository"));
    }
    Ok(path)
}

struct InitPlan {
    repo: PathBuf,
    device: String,
    remote: Option<String>,
    resume: bool,
    initial_id: Option<String>,
    recorded: bool,
}

/// Fails unless `repo` is absent or an empty directory (the worktree is created there).
pub(super) fn check_target(repo: &std::path::Path) -> Result<()> {
    match fs::symlink_metadata(repo) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
        Ok(meta) if meta.is_dir() && fs::read_dir(repo)?.next().is_none() => Ok(()),
        Ok(_) => Err(Code::AlreadyExists.err("the library directory exists and is not empty")),
    }
}

pub(super) fn init_prepare(ctx: &Ctx, params: &Value) -> Result<Prepared> {
    let env = ctx.env;
    let repo = expand_path(env, text(params, "repo").unwrap_or_default())?;
    checked(env, &repo)?;
    let device = text(params, "device").unwrap_or_default().to_owned();
    if RepoState::load(env)?.is_some() {
        return Err(Code::AlreadyExists.err("this machine already has a library"));
    }
    let s = staging(env);
    checked(env, s.dir())?;
    let resume = s.dir().try_exists()?;
    let mut initial_id = None;
    let mut recorded = false;
    let mut head = None;
    let mut live = None;
    let mut begun = false;
    if resume && fs::read_dir(s.dir())?.next().is_some() {
        initial_id = s.staged_repo_id()?;
        head = s.head()?;
        recorded = s.has_remote_record()?;
        let configured = s.remote()?;
        if configured.is_some() && configured.as_deref() != text(params, "remote") {
            return Err(Code::Blocked.err("resume with the originally approved remote"));
        }
        live = s.worktree_head(&repo)?;
        begun = s.owns(&repo)?;
    }
    if !begun {
        check_target(&repo)?;
    }
    let remote = text(params, "remote").map(str::to_owned);
    let mut effects = Effects::none();
    let mut summary = vec![format!(
        "在 {} 建立一个空的知识库，这台电脑叫「{device}」",
        repo.display()
    )];
    let mut details = Vec::new();
    if resume {
        effects.push(EffectKind::LayoutChange, None, "接着做完上次中断的建立");
        summary.push("上次建立到一半中断了，这次接着做完；只认当时那个空库".into());
        details.push(format!(
            "库的标识 {}",
            initial_id.as_deref().unwrap_or("还没有")
        ));
        details.push(format!(
            "现在的提交 {}",
            head.as_deref().unwrap_or("还没有")
        ));
    }
    let mut destination: Option<(PathBuf, u64, u64)> = None;
    if let Some(url) = &remote {
        // The same checks `set_remote` runs after the confirmation, so nothing that would be
        // refused later reaches the prompt or leaves a half-built library behind.
        let dir = local_bare(ctx, url)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let meta = fs::metadata(&dir)?;
            destination = Some((fs::canonicalize(dir)?, meta.dev(), meta.ino()));
        }
        check_remote_url(url)?;
        effects.push(
            EffectKind::RemoteChange,
            Some(url.clone()),
            "知识库的改动会推送到这个仓库",
        );
        summary.push(format!("用 {url} 作为私有仓库，知识库会推送到那里"));
    }
    let binding = ConfirmationBinding::new(
        "repo.init",
        vec![repo.display().to_string()],
        digest_json(&(resume, &head, &initial_id, live, recorded))?,
        device.clone(),
        digest_json(&(&repo, &device, &remote, &destination))?,
    );
    Ok(Prepared {
        binding,
        effects,
        summary,
        details,
        state: Box::new(InitPlan {
            repo,
            device,
            remote,
            resume,
            initial_id,
            recorded,
        }),
    })
}

pub(super) fn init_commit(
    ctx: &Ctx,
    tx: Tx,
    prepared: Prepared,
    _: Option<Confirmation>,
) -> Result<Value> {
    let plan: InitPlan = downcast(prepared)?;
    let staging = staging(ctx.env);
    let repo_id = plan
        .initial_id
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    let commit = if plan.resume {
        // A crash before remote installation leaves an initial commit but no
        // approval. Verify the empty root first, then install the reviewed URL.
        let remote = if plan.recorded {
            plan.remote.as_deref()
        } else {
            None
        };
        staging.resume_init(&tx.lock, &plan.repo, &repo_id, remote)?
    } else {
        staging.init(&tx.lock)?;
        let commit = staging.commit(&tx.lock, &Library::init_changeset(&repo_id, COMMON)?)?;
        staging.checkout(&tx.lock, &plan.repo, &commit)?;
        commit
    };
    let library = Library::open(&plan.repo)?;
    library.validate()?;
    if library.repo_id() != repo_id {
        return Err(Code::RepoMismatch.err("the checked-out library is not the one just created"));
    }
    if let Some(url) = &plan.remote {
        staging.set_remote(&tx.lock, url)?;
        let path = remote_dir(ctx.env, url)?
            .ok_or_else(|| Code::NotFound.err("the remote is not an existing bare repository"))?;
        RemoteState {
            repo_id: repo_id.clone(),
            url: url.clone(),
            path: Some(path),
        }
        .save(ctx.env)?;
    }
    RepoState {
        repo: plan.repo.clone(),
        repo_id: repo_id.clone(),
        device: plan.device,
    }
    .save(ctx.env)?;
    Ok(serde_json::to_value(Init {
        repo_id,
        repo: plan.repo,
        staging: staging.dir().to_path_buf(),
        commit,
    })?)
}

pub(super) struct SyncPlan {
    pub head: String,
    pub remote: Option<String>,
    pub state: RepoState,
}

/// Check service approval first. C1 independently verifies the physical
/// repository or the hosted repository identity again before publishing.
pub(super) fn approved_remote(ctx: &Ctx, state: &RepoState, url: &str) -> Result<RemoteState> {
    let changed = || {
        Code::Blocked
            .err("the configured remote is not the one approved on this machine; nothing is pushed")
    };
    let approved = RemoteState::load(ctx.env)?.ok_or_else(changed)?;
    if approved.repo_id != state.repo_id
        || approved.url != url
        || remote_dir(ctx.env, url)? != approved.path
        || approved.path.is_none() && crate::v2::git::publish::local_remote_path(url).is_some()
    {
        return Err(changed());
    }
    Ok(approved)
}

/// `main`, once nothing on this machine is half done: it is the trusted library's, the checkout
/// only lags behind a reviewed tip, and no import stopped between its commit and `local.toml`.
/// Required before this machine syncs or commits on top of it.
pub(super) fn settled_head(ctx: &Ctx, active: &Active, staging: &Staging) -> Result<String> {
    let head = staging
        .head()?
        .ok_or_else(|| Code::NotFound.err("no staging history"))?;
    check_commit_identity(staging, &head, &active.state)?;
    crate::v2::secrets::publish::settled(ctx.env, &head)?;
    let live = staging
        .worktree_head(&active.state.repo)?
        .ok_or_else(|| Code::Blocked.err("missing active checkout"))?;
    check_commit_identity(staging, &live, &active.state)?;
    // A frozen checkout is allowed to lag. An arbitrary replacement of main
    // is not proof of review: only C1 integration/repair or a trusted tip is.
    if live != head && !staging.reviewed(&head) && !staging.is_trusted_tip(&head)? {
        // What `sync.check` finds in it, when that is why nobody reviewed it.
        let findings = staging
            .check_sync(&head, None, None)
            .err()
            .and_then(|e| e.details)
            .and_then(|mut d| d.get_mut("findings").map(Value::take))
            .unwrap_or_else(|| json!([]));
        return Err(Code::Blocked
            .err("review the unrecognized staging tip before syncing")
            .details(json!({"commit":head,"next":"sync.repair","findings":findings})));
    }
    // An import that committed but has not finished (its record is still there) keeps sync
    // paused, whatever the worktree and local.toml look like.
    if !matches!(
        pending_import(ctx.env, &active.state, staging, &head)?,
        Pending::None
    ) {
        return Err(Code::Blocked
            .err("an import was committed but not finished on this machine; finish it with the same import command first")
            .details(json!({"commit": head})));
    }
    // A joined device can hold a published default layout without having
    // selected one locally. Only an unpublished layout can be an A4 half-import.
    if active.local.is_none()
        && !staging.reviewed(&head)
        && !staging.is_trusted_tip(&head)?
        && staging
            .files(&head)?
            .contains_key(&format!("layouts/{DEFAULT_LAYOUT}.toml"))
    {
        return Err(Code::Blocked
            .err("an earlier import was committed but not finished on this machine; run the same import command again to finish it")
            .details(json!({"commit": head})));
    }
    Ok(head)
}

/// Before a round plans anything: find out what became of a publication that was interrupted
/// (`Vault::settle`). `main` may hold its commit, which nothing else on this machine vouches for.
pub(super) fn settle_publication(ctx: &Ctx, lock: &TxLock) -> Result<Option<Value>> {
    if !crate::v2::secrets::publish::interrupted(ctx.env)? {
        return Ok(None);
    }
    let active = active(ctx.env)?;
    if let Some(url) = trusted_staging(ctx.env, &active.state).remote()? {
        approved_remote(ctx, &active.state, &url)?;
    }
    Vault::open(ctx.env)?.settle(lock)
}

pub(super) fn sync_plan(ctx: &Ctx) -> Result<SyncPlan> {
    let active = active(ctx.env)?;
    let staging = trusted_staging(ctx.env, &active.state);
    let head = settled_head(ctx, &active, &staging)?;
    let remote = staging.remote()?;
    if let Some(url) = &remote {
        approved_remote(ctx, &active.state, url)?;
    } else if staging.has_remote_record()? {
        return Err(Code::Blocked.err("approved remote is missing"));
    }
    Ok(SyncPlan {
        head,
        remote,
        state: active.state,
    })
}

/// The source of both sides is one again: nothing is left to resolve.
pub(super) fn settled(ctx: &Ctx, lock: &TxLock, at: u64) -> Result<()> {
    let mut status = Status::load(ctx.env.paths())?;
    status.source = None;
    status.fetched_at = Some(at);
    status.save(lock)
}

/// The effective round of the integrated `head`: the report every sync starts with. What stops
/// an agent's part is said in the report; `Err` when the local Git repository did not give what
/// it should have, a missing or damaged object for one. Then nothing that depends on it counts,
/// and nothing is sent. `asked`: by a person who pressed or typed it just now.
pub(super) fn applied(
    ctx: &Ctx,
    lock: &TxLock,
    head: &str,
    fetched_at: Option<u64>,
    asked: bool,
) -> Result<Value> {
    let round = match asked {
        true => super::effective_ops::round_asked,
        false => super::effective_ops::round,
    };
    let round = || round(ctx.env, lock, head, fetched_at);
    let mut value = applied_by(ctx, lock, round)?;
    value["fetched_at"] = json!(fetched_at);
    Ok(value)
}

/// The round right after something else that a person confirmed here moved the library to
/// `head`. Nobody asked for whatever else waits, so it goes by what holds for a scheduled sync:
/// before the person has seen what automatic writing means the library moves on alone, and what
/// would be written is left for the next sync.
pub(super) fn followed(ctx: &Ctx, lock: &TxLock, head: &str) -> Result<Value> {
    let mode = auto_apply(&active(ctx.env)?)?;
    let status = Status::load(ctx.env.paths())?;
    applied_by(ctx, lock, || match sync::disclosure(mode, &status) {
        None => super::effective_ops::round(ctx.env, lock, head, None),
        Some(_) => super::effective_ops::listed(ctx.env, lock, head),
    })
}

fn applied_by(ctx: &Ctx, lock: &TxLock, round: impl FnOnce() -> Result<Value>) -> Result<Value> {
    let local = |e: crate::Error| match Code::GitFailed.is(&e) {
        true => Err(with(e, &json!({"reason": "local_git"}))),
        false => Ok(json!({"error":e})),
    };
    let mut value = json!({});
    // C5 writeback detection precedes C4. This round never accepts a frozen
    // change, even when the user has just confirmed a source merge.
    match super::takeover_ops::writeback(ctx.env, lock) {
        Ok(Some(report)) => value["takeover"] = report,
        Ok(None) => {}
        Err(e) => value["takeover"] = local(e)?,
    }
    // The agents were asked before the lock was taken; one that did not answer in time only
    // holds back its own targets.
    value["apply"] = match round() {
        Ok(report) => report,
        Err(e) => local(e)?,
    };
    Ok(value)
}

/// Integrate, apply and publish a confirmed resolution, all under the one lock.
fn resolve(
    ctx: &Ctx,
    tx: Tx,
    mut plan: SyncPlan,
    incoming: Incoming,
    choices: BTreeMap<String, Side>,
    proof: Option<Confirmation>,
) -> Result<Value> {
    {
        let s = trusted_staging(ctx.env, &plan.state);
        let vault = Vault::open(ctx.env)?;
        plan.head = s.integrate(
            &tx.lock,
            &incoming,
            &s.source_drafts(&plan.state.repo)?,
            &choices,
            proof.as_ref(),
            &|r| vault.check(&tx.lock, r),
        )?;
    }
    let at = super::effective_ops::now();
    settled(ctx, &tx.lock, at)?;
    let mut value = applied(ctx, &tx.lock, &plan.head, Some(at), false).map_err(|e| {
        let facts = json!({"received": true, "publication": "not_published"});
        with(e, &facts)
    })?;
    let result = if plan.head == incoming.remote() {
        SyncRun {
            head: plan.head.clone(),
            remote: Some(plan.head),
            pushed: false,
        }
    } else if let Some(url) = &plan.remote {
        let vault = Vault::open(ctx.env)?;
        // Exactly the commit and remote decided under this lock; a moved `main` or a changed
        // remote is `plan_changed` and nothing is sent.
        // C3: the destination is captured before the push. A transport failure is not proof
        // that nothing arrived; it is reconciled against the same approved remote, never
        // retried to find out.
        let publication = Publication::capture(ctx.env).ok();
        match trusted_staging(ctx.env, &plan.state).push_checked(
            &tx.lock,
            &plan.head,
            Some(url),
            &|r| vault.check(&tx.lock, r),
        ) {
            Ok(pushed) => SyncRun {
                head: plan.head,
                remote: Some(pushed.remote),
                pushed: pushed.updated,
            },
            Err(e) if e.code == Code::GitFailed.as_str() => {
                let state = publication.map(|p| p.reconcile(ctx.env, &tx.lock));
                if state == Some(PublicationState::Published) {
                    SyncRun {
                        remote: Some(plan.head.clone()),
                        head: plan.head,
                        pushed: true,
                    }
                } else {
                    let (state, next) = match state {
                        Some(PublicationState::NotPublished) if !unanswered(&e) => (
                            "not_published",
                            "nothing reached the remote; run sync again to plan anew",
                        ),
                        _ => ("unknown", UNANSWERED),
                    };
                    let mut details = e.details.clone().unwrap_or_else(|| json!({}));
                    details["publication"] = json!(state);
                    details["next"] = json!(next);
                    return Err(e.details(details));
                }
            }
            Err(e) => return Err(e),
        }
    } else {
        SyncRun {
            head: plan.head,
            remote: None,
            pushed: false,
        }
    };
    value["head"] = json!(result.head);
    value["remote"] = json!(result.remote);
    value["pushed"] = json!(result.pushed);
    Ok(value)
}

/// Names of unreviewed worktree files one status lists; `external_changes` counts them all.
const EXTERNAL_PATHS: usize = 200;

/// The remote as a person recognizes it: no user name, credential or query, and a local
/// directory only as such.
fn shown_remote(url: &str) -> String {
    if local_remote_path(url).is_some() {
        return "本机目录".into();
    }
    let shown = match url::Url::parse(url) {
        Ok(u) => u.host_str().map(|host| {
            let port = u.port().map(|p| format!(":{p}")).unwrap_or_default();
            format!("{}://{host}{port}{}", u.scheme(), u.path())
        }),
        // `user@host:path`
        Err(_) => url
            .rsplit_once('@')
            .map(|(_, rest)| rest)
            .filter(|rest| rest.contains(':'))
            .map(|rest| rest.split(['?', '#']).next().unwrap_or(rest).to_owned()),
    };
    shown.map_or_else(|| "无法识别的地址".into(), |s| redact(&s))
}

/// The `sync.repair` action that gets this machine out of what `sync.run` stops at, if one
/// does. An import that only has to be run again is not one of them.
fn repair_needed(
    ctx: &Ctx,
    active: &Active,
    staging: &Staging,
    head: &str,
    live: &str,
    publication: &Result<Option<Value>>,
) -> Result<Option<&'static str>> {
    match publication {
        Err(e) if is_damaged(e) => return Ok(Some("rebuild_record")),
        Err(e) => return Err(e.clone()),
        Ok(Some(open)) if !open["stop"].is_null() => return Ok(Some("give_up")),
        Ok(_) => {}
    }
    // The next round settles it; a repair would get in its way.
    if crate::v2::secrets::publish::settled(ctx.env, head).is_err() {
        return Ok(None);
    }
    match pending_import(ctx.env, &active.state, staging, head)? {
        Pending::Resumable(_) => return Ok(None),
        Pending::Foreign => {
            let record = read_pending(ctx.env)?.unwrap_or_default();
            return Ok(Some(
                match staging.resumable(&record, &active.state.repo_id, head) {
                    true => "resume_import",
                    false => "abandon",
                },
            ));
        }
        Pending::None => {}
    }
    if staging.needs_path_repair(head)? {
        return Ok(Some("normalize_paths"));
    }
    let known = live == head || staging.reviewed(head) || staging.is_trusted_tip(head)?;
    Ok((!known).then_some("review_main"))
}

fn auto_apply(active: &Active) -> Result<AutoApply> {
    match &active.local {
        Some(local) => AutoApply::from_local_toml(&local.text),
        None => Ok(AutoApply::Text),
    }
}

pub(super) fn status(ctx: &Ctx, _: &Value) -> Result<Value> {
    let active = active(ctx.env)?;
    let s = trusted_staging(ctx.env, &active.state);
    let head = s
        .head()?
        .ok_or_else(|| Code::NotFound.err("no library commit"))?;
    check_commit_identity(&s, &head, &active.state)?;
    let (unpushed, oldest) = s.backlog(&head)?;
    let status = Status::load(ctx.env.paths())?;
    let ledger = super::effective_ops::ledger(ctx.env)?;
    let remote = s.anchor()?;
    let source = super::effective_ops::current_stop(&s, &status)?;
    let url = s.remote()?;
    let (live, external) = s.external_paths(&active.state.repo)?;
    let mode = auto_apply(&active)?;
    let publication = unfinished(ctx.env);
    let repair = repair_needed(ctx, &active, &s, &head, &live, &publication)?;
    let mut out = json!({
        "repo_id": active.state.repo_id,
        "remote_configured": url.is_some(),
        "remote_url": url.as_deref().map(shown_remote),
        "repair": repair.map(|action| json!({"action": action})),
        "publication": publication.ok().flatten(),
        "disclosure": sync::disclosure(mode, &status),
        "external_paths": external.iter().take(EXTERNAL_PATHS).collect::<Vec<_>>(),
        "head": head,
        "checkout": live,
        "path_backups":s.path_backups(&active.state.repo)?.into_iter()
            .map(|(commit,path)| json!({"commit":commit,"name":path.file_name().and_then(|n| n.to_str()),"remove":"sync.remove_path_backup"}))
            .collect::<Vec<_>>(),
        "remote": remote,
        "unpushed": unpushed,
        "oldest": oldest,
        "backlog_seconds": oldest.map(|at| super::effective_ops::now().saturating_sub(at)),
        "fetched_at": status.fetched_at,
        "last_remote_check": status.last_remote_check,
        "applied": ledger.applied,
        "held": ledger.held.iter().map(|h| h.key.to_string()).collect::<Vec<_>>(),
        "pins": ledger.pins.iter().map(|p| p.key.to_string()).collect::<Vec<_>>(),
        "declined": super::effective_ops::declined(ctx.env, &active.state, &ledger, false).ok(),
        "external_changes": external.len(),
        "conflicts": source.map(|s| s.conflicts.clone()).unwrap_or_default(),
        "source": source,
        "summary": status.summary,
        "notices": status.notices,
        "paused": status.paused,
        "failure": status.failure.as_ref().map(|f| json!({
            "plan": f.plan,
            "count": f.count,
            "error": status.refusal(ctx.env.home()),
        })),
        "last_error": status.last_error,
        "disagreeing": super::beside::status(ctx, &ledger),
    });
    if let Some(warning) = super::retention::warning(ctx.env) {
        out["cleanup"] = json!(warning);
    }
    super::interrupted::overview(ctx.env, &mut out);
    Ok(out)
}

pub(super) fn check(ctx: &Ctx, _: &Value) -> Result<Value> {
    let active = active(ctx.env)?;
    let s = trusted_staging(ctx.env, &active.state);
    let head = s
        .head()?
        .ok_or_else(|| Code::NotFound.err("no library commit"))?;
    check_commit_identity(&s, &head, &active.state)?;
    let drafts = s.check_sync(
        &head,
        active.local.as_ref().map(|l| l.text.as_str()),
        Some(&active.state.repo),
    )?;
    let (unpushed, _) = s.backlog(&head)?;
    if s.head()?.as_ref() != Some(&head) {
        return Err(Code::PlanChanged.err("staging changed during check"));
    }
    Ok(
        json!({"head":head,"precommit":true,"prepush":true,"unpushed":unpushed,
        "external_changes":drafts}),
    )
}

struct Resolution(SyncPlan, Incoming, BTreeMap<String, Side>);

pub(super) fn resolve_prepare(ctx: &Ctx, params: &Value) -> Result<Prepared> {
    super::effective_ops::locked(ctx, |lock| {
        Vault::open(ctx.env)?.require_member()?;
        let plan = sync_plan(ctx)?;
        let url = plan
            .remote
            .as_deref()
            .ok_or_else(|| Code::NotFound.err("configure a remote first"))?;
        let s = trusted_staging(ctx.env, &plan.state);
        let source = Status::load(ctx.env.paths())?.source;
        // The conflicts the person looked at, before anyone is asked: a later sync may have
        // stopped at other content since.
        if let Some(seen) = text(params, "version") {
            if source.as_ref().is_none_or(|s| s.stamp != seen) {
                return Err(Code::PlanChanged
                    .err("the conflicts are not the ones that were listed; list them again"));
            }
        }
        let stop = source.ok_or_else(|| Code::NotFound.err("no source conflicts"))?;
        let mut incoming =
            s.stopped(lock, url, &s.source_drafts(&plan.state.repo)?, &stop.stamp)?;
        let entry = text(params, "entry").unwrap_or_default();
        let choice = text(params, "choice").unwrap_or_default();
        let mut choices = BTreeMap::new();
        if let Some(others) = params["others"].as_object() {
            for (key, value) in others {
                choices.insert(
                    key.clone(),
                    match value.as_str() {
                        Some("local") => Side::Local,
                        Some("remote") => Side::Remote,
                        _ => {
                            return Err(Code::InvalidParams
                                .err("others requires local or remote for every entry"))
                        }
                    },
                );
            }
        }
        if !incoming.conflicts().contains(entry) || choices.contains_key(entry) {
            return Err(Code::InvalidParams.err("select a single listed conflict per decision"));
        }
        match (choice, text(params, "content")) {
            ("merged", Some(content)) => {
                s.merge_note(&mut incoming, entry, content)?;
                let id = entry.trim_start_matches("notes/");
                format_v1::read_note(id, content).map_err(|bad| bad.error(id))?;
            }
            ("local" | "remote", None) => {}
            _ => return Err(Code::InvalidParams.err("only a merged note takes content")),
        }
        choices.insert(
            entry.into(),
            if choice == "local" {
                Side::Local
            } else {
                Side::Remote
            },
        );
        for (key, side) in &choices {
            let written = key == entry && choice == "merged";
            if *side == Side::Remote && !written {
                readable(&s, incoming.remote(), key)?;
            }
        }
        let binding = incoming.resolution_binding(&choices)?;
        let mut summary = vec![format!(
            "按你的选择解决 {} 处冲突，然后检查并推送到私有仓库",
            choices.len()
        )];
        let mut details = vec![
            format!("本机的提交 {}", plan.head),
            format!("私有仓库的提交 {}", incoming.remote()),
        ];
        if let Some(content) = text(params, "content") {
            details.push(format!(
                "合并后内容的摘要 {}",
                crate::v2::contract::sha256_hex(content.as_bytes())
            ));
        }
        for (key, decision) in &choices {
            let side = if key == entry && choice == "merged" {
                "合并后的内容"
            } else if *decision == Side::Local {
                "这台电脑的版本"
            } else {
                "私有仓库的版本"
            };
            summary.push(format!("{}：用{side}", entry_words(key)));
            summary.extend(set_words(&s, &plan.head, incoming.remote(), key, &choices)?);
        }
        Ok(Prepared {
            binding,
            effects: Effects::none(),
            summary,
            details,
            state: Box::new(Resolution(plan, incoming, choices)),
        })
    })
}

/// A merge made here holds no note that cannot be read, so that version cannot be the one picked.
fn readable(s: &Staging, remote: &str, entry: &str) -> Result<()> {
    let Some(id) = entry.strip_prefix("notes/") else {
        return Ok(());
    };
    let Some(text) = s.show(remote, &format!("{entry}.md"))? else {
        return Ok(());
    };
    let Err(bad) = format_v1::read_note(id, &String::from_utf8_lossy(&text)) else {
        return Ok(());
    };
    let mut e = bad.error(id);
    e.message = format!(
        "私有仓库里「{id}」的那一版选不了：{}。选这台电脑的版本，或者把两边的文字合并成一篇写对的",
        bad.words()
    );
    Err(e)
}

/// What a decision about an entry one side deleted does to the sets.
fn set_words(
    s: &Staging,
    local: &str,
    remote: &str,
    key: &str,
    choices: &BTreeMap<String, Side>,
) -> Result<Vec<String>> {
    let Some((keeps, mut kept)) = s.kept(local, remote, key)? else {
        return Ok(Vec::new());
    };
    // A set the other side deleted stays when that was decided too.
    let stays = |set: &SetName| choices.get(&format!("sets/{}", set.id)) == Some(&keeps);
    kept.gone.retain(|set| !stays(set));
    let name = |set: &SetName| format!("「{}」", set.title);
    let names = |sets: &[SetName]| sets.iter().map(name).collect::<Vec<_>>().join("、");
    let mut out = Vec::new();
    if choices.get(key) != Some(&keeps) {
        let commit = match keeps {
            Side::Local => local,
            Side::Remote => remote,
        };
        let sets = s.sets_naming(commit, key)?;
        if !sets.is_empty() {
            out.push(format!("从这些分组里去掉：{}", names(&sets)));
        }
        return Ok(out);
    }
    if !kept.back.is_empty() {
        out.push(format!("放回这些分组：{}", names(&kept.back)));
    }
    if !kept.gone.is_empty() {
        out.push(format!(
            "原来还在这些分组里，分组现在没有了，要用就自己加到别的分组：{}",
            names(&kept.gone)
        ));
    }
    for r in &kept.replaced {
        out.push(format!(
            "分组{}里已经改用「{}」，这一条不放回去",
            name(&r.set),
            r.by
        ));
    }
    Ok(out)
}

/// `notes/guardrails` as people say it: `文字「guardrails」`.
fn entry_words(key: &str) -> String {
    use crate::v2::contract::EntryKind::*;
    let named = [Note, Skill, Mcp, Set, Layout]
        .into_iter()
        .find_map(|kind| Some((kind, key.strip_prefix(kind.dir())?.strip_prefix('/')?)));
    match named {
        Some((kind, id)) => format!("{}「{id}」", kind.label()),
        None => key.to_owned(),
    }
}

pub(super) fn resolve_commit(
    ctx: &Ctx,
    tx: Tx,
    p: Prepared,
    proof: Option<Confirmation>,
) -> Result<Value> {
    let Resolution(plan, incoming, choices) = downcast(p)?;
    resolve(ctx, tx, plan, incoming, choices, proof)
}

#[cfg(test)]
mod remote_tests {
    use super::shown_remote;

    #[test]
    fn a_shown_remote_carries_no_user_credential_query_or_local_path() {
        for (url, shown) in [
            ("/Users/fictional/library.git", "本机目录"),
            ("file:///Users/fictional/library.git", "本机目录"),
            (
                "https://github.com/org/repo.git",
                "https://github.com/org/repo.git",
            ),
            (
                "https://user:pw@example.invalid:8443/org/repo.git?token=abc#frag",
                "https://example.invalid:8443/org/repo.git",
            ),
            (
                "https://ghp_token@github.com/org/repo.git",
                "https://github.com/org/repo.git",
            ),
            (
                "ssh://git:pw@github.com:22/org/repo.git",
                "ssh://github.com:22/org/repo.git",
            ),
            ("git@github.com:org/repo.git", "github.com:org/repo.git"),
            ("token:pw@github.com:org/repo.git", "无法识别的地址"),
            ("not a remote", "无法识别的地址"),
        ] {
            assert_eq!(shown_remote(url), shown, "{url}");
        }
        let token = format!("https://example.invalid/ghp_{}/repo.git", "a".repeat(36));
        assert_eq!(
            shown_remote(&token),
            "https://example.invalid/[redacted]/repo.git"
        );
    }
}

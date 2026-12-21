//! `repo.init` and `sync.run` (A6).
use super::{
    state::{
        active, checked, expand_path, pending_import, remote_dir, reviewed_head, staging,
        trusted_staging, Pending, RemoteState, RepoState, DEFAULT_LAYOUT,
    },
    Ctx, Prepared, Tx,
};
use crate::{
    v2::{
        contract::{
            api::{Init, SyncRun},
            digest_json,
            error::Code,
            Confirmation, ConfirmationBinding, EffectKind, Effects,
        },
        git::publish::check_remote_url,
        library::Library,
        secrets::grants::{Publication, PublicationState},
    },
    Result,
};
use serde_json::{json, Value};
use std::{fs, io::ErrorKind, path::PathBuf};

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
    if resume && fs::read_dir(s.dir())?.next().is_some() {
        initial_id = s.staged_repo_id()?;
        head = s.head()?;
        recorded = s.has_remote_record()?;
        let configured = s.remote()?;
        if configured.is_some() && configured.as_deref() != text(params, "remote") {
            return Err(Code::Blocked.err("resume with the originally approved remote"));
        }
        live = s.worktree_head(&repo)?;
    }
    if live.is_none() {
        check_target(&repo)?;
    }
    let remote = text(params, "remote").map(str::to_owned);
    let mut effects = Effects::none();
    let mut summary = vec![format!(
        "create an empty library at {} for device {device}",
        repo.display()
    )];
    if resume {
        effects.push(
            EffectKind::LayoutChange,
            None,
            "verify and finish the interrupted initialization",
        );
        summary.push(format!(
            "续做初始化，仅接受原始空库，库 ID {}，提交 {}",
            initial_id.as_deref().unwrap_or("待创建"),
            head.as_deref().unwrap_or("无")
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
            "library commits will be pushed to this repository",
        );
        summary.push(format!("push the library to {url}"));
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

struct SyncPlan {
    head: String,
    remote: Option<String>,
    state: RepoState,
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

pub(super) fn sync_prepare(ctx: &Ctx, _: &Value) -> Result<Prepared> {
    let active = active(ctx.env)?;
    // Only a consistent machine publishes: `main` holds the trusted library, the worktree is
    // checked out at it, and an import that created a layout has recorded it.
    let head = reviewed_head(ctx.env, &active.state)?;
    let staging = trusted_staging(ctx.env, &active.state);
    // An import that committed but has not finished (its record is still there) keeps sync
    // paused, whatever the worktree and local.toml look like.
    if !matches!(
        pending_import(ctx.env, &active.state, &staging, &head)?,
        Pending::None
    ) {
        return Err(Code::Blocked
            .err("an import was committed but not finished on this machine; finish it with the same import command first")
            .details(json!({"commit": head})));
    }
    // A joined device can hold a published default layout without having
    // selected one locally. Only an unpublished layout can be an A4 half-import.
    if active.local.is_none()
        && !staging.is_trusted_tip(&head)?
        && staging
            .files(&head)?
            .contains_key(&format!("layouts/{DEFAULT_LAYOUT}.toml"))
    {
        return Err(Code::Blocked
            .err("an earlier import was committed but not finished on this machine; run the same import command again to finish it")
            .details(json!({"commit": head})));
    }
    let remote = staging.remote()?;
    let remote_id = match &remote {
        Some(url) => digest_json(&(url, approved_remote(ctx, &active.state, url)?.path))?,
        None => String::new(),
    };
    let summary = vec![match &remote {
        Some(url) => format!("check outgoing history and fast-forward {url} to {head}"),
        None => "no remote is configured; nothing is pushed".to_owned(),
    }];
    Ok(Prepared {
        binding: ConfirmationBinding::new(
            "sync.run",
            Vec::new(),
            head.clone(),
            remote_id.clone(),
            digest_json(&(&head, &remote_id))?,
        ),
        effects: Effects::none(),
        summary,
        state: Box::new(SyncPlan {
            head,
            remote,
            state: active.state,
        }),
    })
}

pub(super) fn sync_commit(
    ctx: &Ctx,
    tx: Tx,
    prepared: Prepared,
    _: Option<Confirmation>,
) -> Result<Value> {
    let plan: SyncPlan = downcast(prepared)?;
    let result = if let Some(url) = &plan.remote {
        // Exactly the commit and remote decided under this lock; a moved `main` or a changed
        // remote is `plan_changed` and nothing is sent.
        // C3: the destination is captured before the push. A transport failure is not proof
        // that nothing arrived; it is reconciled against the same approved remote, never
        // retried to find out.
        let publication = Publication::capture(ctx.env).ok();
        match trusted_staging(ctx.env, &plan.state).push_exact(&tx.lock, &plan.head, Some(url)) {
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
                        Some(PublicationState::NotPublished) => (
                            "not_published",
                            "nothing reached the remote; run sync again to plan anew",
                        ),
                        _ => (
                            "unknown",
                            "the push may have arrived; nothing is retried until the remote is checked again",
                        ),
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
    // C4: the published `main` is applied on this machine by tiers. Only plain text moves;
    // everything else is frozen for `sync.held`. A failed round never undoes the push.
    let mut value = serde_json::to_value(&result)?;
    // C5: an earlier tool that wrote its markers back since the takeover pauses the affected
    // landings before the round runs (the round then leaves them alone).
    match super::takeover_ops::writeback(ctx.env, &tx.lock) {
        Ok(Some(report)) => value["takeover"] = report,
        Ok(None) => {}
        Err(e) => value["takeover"] = json!({ "error": e }),
    }
    match super::effective_ops::round(ctx.env, &tx.lock, &result.head) {
        Ok(Some(report)) => value["apply"] = report,
        Ok(None) => {}
        Err(e) => value["apply"] = json!({ "error": e }),
    }
    Ok(value)
}

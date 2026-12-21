//! `repo.init` and `sync.run` (A6).
use super::{
    state::{checked, expand_path, staging, RepoState},
    Ctx, Prepared, Tx,
};
use crate::{
    format_v1,
    v2::{
        contract::{
            api::{Init, SyncRun},
            digest_json,
            error::Code,
            sha256_hex, Confirmation, ConfirmationBinding, EffectKind, Effects,
        },
        library::Library,
    },
    Result,
};
use serde_json::Value;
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
}

/// Fails unless `repo` is absent or an empty directory (the worktree is created there).
fn check_target(repo: &std::path::Path) -> Result<()> {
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
    if fs::symlink_metadata(env.paths().staging()).is_ok() {
        return Err(Code::AlreadyExists.err(
            "a staging repository exists without a library record; an earlier init did not finish",
        ));
    }
    check_target(&repo)?;
    let remote = text(params, "remote").map(str::to_owned);
    let mut effects = Effects::none();
    let mut summary = vec![format!(
        "create an empty library at {} for device {device}",
        repo.display()
    )];
    if let Some(url) = &remote {
        local_bare(ctx, url)?;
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
        "",
        device.clone(),
        digest_json(&(&repo, &device, &remote))?,
    );
    Ok(Prepared {
        binding,
        effects,
        summary,
        state: Box::new(InitPlan {
            repo,
            device,
            remote,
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
    staging.init(&tx.lock)?;
    let repo_id = uuid::Uuid::new_v4().to_string();
    let commit = staging.commit(&tx.lock, &Library::init_changeset(&repo_id, COMMON)?)?;
    staging.checkout(&tx.lock, &plan.repo, &commit)?;
    if let Some(url) = &plan.remote {
        staging.set_remote(&tx.lock, url)?;
    }
    Library::open(&plan.repo)?.validate()?;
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
    remote: bool,
}

pub(super) fn sync_prepare(ctx: &Ctx, _: &Value) -> Result<Prepared> {
    super::state::active(ctx.env)?;
    let staging = staging(ctx.env);
    let head = staging
        .head()?
        .ok_or_else(|| Code::NotFound.err("the library has no commit yet"))?;
    let remote = staging.remote()?;
    let remote_id = remote
        .as_deref()
        .map(|url| sha256_hex(url.as_bytes()))
        .unwrap_or_default();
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
            remote: remote.is_some(),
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
    let result = if plan.remote {
        let pushed = staging(ctx.env).push(&tx.lock)?;
        SyncRun {
            head: plan.head,
            remote: Some(pushed.remote),
            pushed: pushed.updated,
        }
    } else {
        SyncRun {
            head: plan.head,
            remote: None,
            pushed: false,
        }
    };
    Ok(serde_json::to_value(result)?)
}

/// Used by `import.commit`: write the first `local.toml` once the selected layout exists in the
/// checked-out library, after validating it against the tree.
pub(super) fn write_local(ctx: &Ctx, state: &RepoState, layout: &str) -> Result<bool> {
    let path = state.repo.join("layouts").join(format!("{layout}.toml"));
    if !path.is_file() {
        return Ok(false);
    }
    let text = super::state::local_toml(state, layout)?;
    format_v1::validate(&state.repo, Some(&text))?;
    super::state::write_private(ctx.env, &ctx.env.paths().local_toml(), &text)?;
    Ok(true)
}

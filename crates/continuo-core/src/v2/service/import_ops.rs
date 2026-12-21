//! `local.scan`, `import.preview` and `import.commit` (A6 wiring around A4).
use super::{
    repo_ops::{downcast, text},
    state::{
        active, check_commit_identity, checked, expand_path, local_toml, trusted_staging,
        write_private, Active, Landing, Landings, RepoState, DEFAULT_LAYOUT,
    },
    Ctx, Prepared, Tx,
};
use crate::{
    v2::{
        adapter,
        contract::{
            api::{ImportCommit, Scan},
            digest_json,
            error::Code,
            is_id, Adapter, Confirmation, ConfirmationBinding, Effects, HostEnv, Instance,
            PathScope, RepoChangeset, ScopedView,
        },
        git::publish::Staging,
        import::{self, ImportRequest},
        layout::single,
        library::Library,
    },
    Error, Result,
};
use serde_json::{json, Value};
use std::path::PathBuf;

fn strings(params: &Value, key: &str) -> Vec<String> {
    params
        .get(key)
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

fn host(ctx: &Ctx, roots: Vec<PathBuf>) -> HostEnv {
    HostEnv {
        home: ctx.env.home().to_path_buf(),
        env: Default::default(),
        roots,
    }
}

/// Lexical and physical check of every root before a view opens it.
fn view(ctx: &Ctx, scopes: &[PathScope]) -> Result<ScopedView> {
    for scope in scopes {
        checked(ctx.env, &scope.root)?;
    }
    ScopedView::new(scopes)
}

/// The instance of `adapter` whose configuration root is exactly `root`.
pub(super) fn instance_at(ctx: &Ctx, adapter: &dyn Adapter, root: &PathBuf) -> Result<Instance> {
    let host = host(ctx, vec![root.clone()]);
    let scopes = adapter.detect_scope(&host)?;
    let detect = view(ctx, &scopes)?;
    adapter
        .detect(&host, &detect)?
        .into_iter()
        .find(|i| &i.home == root)
        .ok_or_else(|| Code::NotFound.err("no configuration of this agent at that root"))
}

pub(super) fn scan(ctx: &Ctx, params: &Value) -> Result<Value> {
    let mut roots = Vec::new();
    for raw in strings(params, "roots") {
        let root = expand_path(ctx.env, &raw)?;
        checked(ctx.env, &root)?;
        roots.push(root);
    }
    let host = host(ctx, roots);
    let mut instances = Vec::new();
    for id in adapter::builtin_ids() {
        let adapter = adapter::builtin(id)?;
        let scopes = adapter.detect_scope(&host)?;
        let detect = view(ctx, &scopes)?;
        instances.extend(adapter.detect(&host, &detect)?);
    }
    Ok(serde_json::to_value(Scan { instances })?)
}

/// Everything an import request borrows, owned in one place.
struct Source {
    active: Active,
    adapter: Box<dyn Adapter>,
    instance: Instance,
    view: ScopedView,
    parent: Option<String>,
    layout: String,
    select: Option<Vec<String>>,
    /// Layout IDs in the reviewed parent tree (never the worktree's untracked files).
    layouts: Vec<String>,
    /// An earlier import committed `parent` but did not finish on this machine: the worktree
    /// is not at it, or the layout it created has no `local.toml` yet.
    unfinished: bool,
}

impl Source {
    fn open(ctx: &Ctx, params: &Value) -> Result<Self> {
        let active = active(ctx.env)?;
        let root = expand_path(ctx.env, text(params, "root").unwrap_or_default())?;
        checked(ctx.env, &root)?;
        let adapter = adapter::builtin(text(params, "agent").unwrap_or_default())?;
        let instance = instance_at(ctx, adapter.as_ref(), &root)?;
        let scope = adapter.scope(&instance)?;
        let view = view(ctx, &scope.read)?.with_fields(&scope.fields);
        let staging = trusted_staging(ctx.env, &active.state);
        let parent = staging.head()?;
        let layout = active
            .local
            .as_ref()
            .map_or(DEFAULT_LAYOUT.to_owned(), |l| l.layout.clone());
        let select = params.get("select").map(|_| strings(params, "select"));
        let mut layouts = Vec::new();
        let mut unfinished = false;
        if let Some(head) = &parent {
            check_commit_identity(&staging, head, &active.state)?;
            layouts = staging
                .files(head)?
                .keys()
                .filter_map(|p| p.strip_prefix("layouts/")?.strip_suffix(".toml"))
                .filter(|id| is_id(id))
                .map(str::to_owned)
                .collect();
            let at = staging.worktree_head(&active.state.repo)?;
            unfinished = at.as_deref() != Some(head.as_str())
                || (active.local.is_none() && layouts.contains(&layout));
        }
        Ok(Self {
            active,
            adapter,
            instance,
            view,
            parent,
            layout,
            select,
            layouts,
            unfinished,
        })
    }

    fn unfinished_error(&self) -> Error {
        Code::Blocked
            .err("an earlier import was committed but not finished on this machine; run the same import command with --digest again to finish it")
            .details(json!({"commit": self.parent}))
    }

    fn request<'a>(&'a self, ctx: &'a Ctx) -> ImportRequest<'a> {
        ImportRequest {
            library: &self.active.library,
            adapter: self.adapter.as_ref(),
            instance: &self.instance,
            view: &self.view,
            parent: self.parent.as_deref(),
            home: ctx.env.home(),
            layout: &self.layout,
            select: self.select.as_deref(),
            layouts: Some(&self.layouts),
        }
    }
}

pub(super) fn preview(ctx: &Ctx, params: &Value) -> Result<Value> {
    let source = Source::open(ctx, params)?;
    if source.unfinished {
        return Err(source.unfinished_error());
    }
    Ok(serde_json::to_value(import::preview(
        &source.request(ctx),
    )?)?)
}

struct ImportPlan {
    /// `None` finishes the import already committed as `head`.
    changes: Option<RepoChangeset>,
    head: String,
    state: RepoState,
    /// Layout to record in `local.toml` once it exists; `None` when one is already selected.
    layout: Option<String>,
    /// Configuration root the import read: the only root its new layout may approve.
    root: PathBuf,
}

pub(super) fn commit_prepare(ctx: &Ctx, params: &Value) -> Result<Prepared> {
    let source = Source::open(ctx, params)?;
    let layout = source.active.local.is_none().then(|| source.layout.clone());
    if source.unfinished {
        let head = source.parent.clone().unwrap_or_default();
        return Ok(Prepared {
            binding: ConfirmationBinding::new(
                "import.commit",
                Vec::new(),
                head.clone(),
                "finish",
                digest_json(&("finish", &head, &layout))?,
            ),
            effects: Effects::none(),
            summary: vec![format!("finish the import committed as {head}")],
            state: Box::new(ImportPlan {
                changes: None,
                head,
                state: source.active.state.clone(),
                layout,
                root: source.instance.home.clone(),
            }),
        });
    }
    let expected = text(params, "preview").unwrap_or_default();
    // A4 refuses a changed preview (`plan_changed`) and any effect (`blocked`), so what is
    // committed is plain text and needs no confirmation in batch 1.
    let changes = import::commit(&source.request(ctx), expected)?;
    let paths: Vec<String> = changes.paths().map(str::to_owned).collect();
    // The checkout must not meet local edits or untracked files at these paths; refuse before
    // anything is committed instead of after.
    let staging = trusted_staging(ctx.env, &source.active.state);
    let conflicts = staging.conflicts(&source.active.state.repo, &paths)?;
    if !conflicts.is_empty() {
        return Err(Code::ExternalChange
            .err("the active worktree has local changes in files this import writes; nothing was committed")
            .details(json!({"paths": conflicts})));
    }
    let summary = vec![format!(
        "commit {} file(s) to the library: {}",
        paths.len(),
        paths.join(", ")
    )];
    Ok(Prepared {
        binding: ConfirmationBinding::new(
            "import.commit",
            paths,
            changes.parent.clone().unwrap_or_default(),
            expected,
            changes.digest()?,
        ),
        effects: Effects::none(),
        summary,
        state: Box::new(ImportPlan {
            head: changes.parent.clone().unwrap_or_default(),
            changes: Some(changes),
            layout,
            root: source.instance.home.clone(),
            state: source.active.state,
        }),
    })
}

/// Name the stage an import stopped at and what to do; the commit is already in `main`, so
/// sync stays paused until the same import is run again.
fn at_stage(mut error: Error, stage: &str, commit: &str) -> Error {
    let mut details = match error.details.take() {
        Some(Value::Object(map)) => map,
        _ => Default::default(),
    };
    details.insert("stage".into(), json!(stage));
    details.insert("commit".into(), json!(commit));
    details.insert(
        "next".into(),
        json!("the library commit exists but this machine did not finish the import; run the same import command again to finish it (sync is paused until then)"),
    );
    error.details = Some(Value::Object(details));
    error
}

/// Approve the root the new layout's target resolves to (when it is the root the import read),
/// then record the layout in `local.toml`. Validated on the isolated commit tree first.
fn finish_local(
    ctx: &Ctx,
    tx: &Tx,
    staging: &Staging,
    plan: &ImportPlan,
    layout: &str,
    commit: &str,
) -> Result<()> {
    let text = local_toml(&plan.state, layout)?;
    staging.validate_local(&tx.lock, commit, &text)?;
    let library = Library::open(&plan.state.repo)?;
    let target = single::resolve(&library, layout, ctx.env.home(), &Default::default())?;
    if target.home == plan.root {
        let mut landings = Landings::load(ctx.env, &plan.state)?;
        landings.approve(Landing {
            layout: target.layout,
            id: target.id,
            agent: target.agent,
            home: target.home,
        });
        landings.save(ctx.env)?;
    }
    write_private(ctx.env, &ctx.env.paths().local_toml(), &text)
}

pub(super) fn commit_commit(
    ctx: &Ctx,
    tx: Tx,
    prepared: Prepared,
    _: Option<Confirmation>,
) -> Result<Value> {
    let plan: ImportPlan = downcast(prepared)?;
    let staging = trusted_staging(ctx.env, &plan.state);
    let commit = match &plan.changes {
        Some(changes) => {
            // The first local.toml is validated with the candidate tree before the commit.
            let creates = plan
                .layout
                .as_ref()
                .map(|l| format!("layouts/{l}.toml"))
                .filter(|path| changes.paths().any(|p| p == path));
            let local = match (&plan.layout, creates) {
                (Some(layout), Some(_)) => Some(local_toml(&plan.state, layout)?),
                _ => None,
            };
            staging.commit_with_local(&tx.lock, changes, local.as_deref())?
        }
        None => plan.head.clone(),
    };
    staging
        .checkout(&tx.lock, &plan.state.repo, &commit)
        .map_err(|e| at_stage(e, "checkout", &commit))?;
    if let Some(layout) = &plan.layout {
        if staging
            .files(&commit)?
            .contains_key(&format!("layouts/{layout}.toml"))
        {
            finish_local(ctx, &tx, &staging, &plan, layout, &commit)
                .map_err(|e| at_stage(e, "local", &commit))?;
        }
    }
    Ok(serde_json::to_value(ImportCommit {
        commit,
        paths: plan
            .changes
            .iter()
            .flat_map(|c| c.paths().map(str::to_owned))
            .collect(),
    })?)
}

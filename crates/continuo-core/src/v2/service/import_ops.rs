//! `local.scan`, `import.preview` and `import.commit` (A6 wiring around A4).
use super::{
    repo_ops::{downcast, text, write_local},
    state::{active, checked, expand_path, staging, Active, RepoState, DEFAULT_LAYOUT},
    Ctx, Prepared, Tx,
};
use crate::{
    v2::{
        adapter,
        contract::{
            api::{ImportCommit, Scan},
            error::Code,
            Adapter, Confirmation, ConfirmationBinding, Effects, HostEnv, Instance, PathScope,
            RepoChangeset, ScopedView,
        },
        import::{self, ImportRequest},
    },
    Result,
};
use serde_json::Value;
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
        let parent = staging(ctx.env).head()?;
        let layout = active
            .local
            .as_ref()
            .map_or(DEFAULT_LAYOUT.to_owned(), |l| l.layout.clone());
        let select = params.get("select").map(|_| strings(params, "select"));
        Ok(Self {
            active,
            adapter,
            instance,
            view,
            parent,
            layout,
            select,
        })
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
        }
    }
}

pub(super) fn preview(ctx: &Ctx, params: &Value) -> Result<Value> {
    let source = Source::open(ctx, params)?;
    Ok(serde_json::to_value(import::preview(
        &source.request(ctx),
    )?)?)
}

struct ImportPlan {
    changes: RepoChangeset,
    state: RepoState,
    /// Layout to record in `local.toml` once it exists; `None` when one is already selected.
    layout: Option<String>,
}

pub(super) fn commit_prepare(ctx: &Ctx, params: &Value) -> Result<Prepared> {
    let source = Source::open(ctx, params)?;
    let expected = text(params, "preview").unwrap_or_default();
    // A4 refuses a changed preview (`plan_changed`) and any effect (`blocked`), so what is
    // committed is plain text and needs no confirmation in batch 1.
    let changes = import::commit(&source.request(ctx), expected)?;
    let paths: Vec<String> = changes.paths().map(str::to_owned).collect();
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
            changes,
            layout: source.active.local.is_none().then_some(source.layout),
            state: source.active.state,
        }),
    })
}

pub(super) fn commit_commit(
    ctx: &Ctx,
    tx: Tx,
    prepared: Prepared,
    _: Option<Confirmation>,
) -> Result<Value> {
    let plan: ImportPlan = downcast(prepared)?;
    let staging = staging(ctx.env);
    let commit = staging.commit(&tx.lock, &plan.changes)?;
    staging.checkout(&tx.lock, &plan.state.repo, &commit)?;
    if let Some(layout) = &plan.layout {
        write_local(ctx, &plan.state, layout)?;
    }
    Ok(serde_json::to_value(ImportCommit {
        commit,
        paths: plan.changes.paths().map(str::to_owned).collect(),
    })?)
}

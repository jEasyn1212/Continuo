//! `local.scan`, `import.preview` and `import.commit` (A6 wiring around A4).
use super::{
    effective_ops,
    repo_ops::{downcast, text},
    state::{
        active, check_commit_identity, checked, expand_path, local_toml, pending_import,
        trusted_staging, write_private, Active, Pending, PendingImport, RepoState, DEFAULT_LAYOUT,
    },
    targets, Ctx, Prepared, ServiceEnv, Tx,
};
use crate::{
    v2::{
        adapter::{self, host::HostView},
        contract::{
            api::{ImportCommit, Scan},
            digest_json,
            error::Code,
            is_id, Adapter, Confirmation, ConfirmationBinding, Effects, FieldRule, HostEnv,
            Instance, PathScope, RepoChangeset,
        },
        git::publish::Staging,
        import::{self, ImportRequest},
        layout::single,
        library::Library,
    },
    Error, Result,
};
use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
    io::ErrorKind,
    path::{Path, PathBuf},
};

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

fn host(env: &ServiceEnv, roots: Vec<PathBuf>) -> HostEnv {
    HostEnv {
        home: env.home().to_path_buf(),
        env: Default::default(),
        roots,
    }
}

/// Lexical and physical check of every scope before a view opens it.
/// File-only scopes (such as `~/.claude.json` under home) verify each declared file via
/// `verify_node` so home itself is never opened as a tree while `.continuo` remains refused.
pub(super) fn check_scope(env: &super::ServiceEnv, scope: &PathScope) -> Result<()> {
    scope.validate()?;
    let node = |rel: &str| {
        rel.split('/')
            .filter(|seg| !seg.is_empty())
            .fold(scope.root.clone(), |p, seg| p.join(seg))
    };
    if (scope.trees.is_empty() && scope.files.is_empty())
        || scope.trees.iter().any(|t| t.is_empty())
    {
        return checked(env, &scope.root);
    }
    // Only the named files and trees are opened, so only they are checked. A scope rooted at
    // HOME (Codex reads `~/.agents/skills`) never opens the 0.7 directory beside them (D1).
    for rel in &scope.trees {
        checked(env, &node(rel))?;
    }
    for rel in &scope.files {
        let path = node(rel);
        env.check_path(&path)?;
        env.guard().verify_node(&path)?;
    }
    Ok(())
}

/// Lexical and physical check of every root before a view opens it.
fn view(env: &ServiceEnv, scopes: &[PathScope], fields: &[FieldRule]) -> Result<HostView> {
    for scope in scopes {
        check_scope(env, scope)?;
    }
    HostView::open(scopes, fields)
}

/// The instance of `adapter` whose configuration root is exactly `root`.
pub(super) fn instance_at(
    env: &ServiceEnv,
    adapter: &dyn Adapter,
    root: &PathBuf,
) -> Result<Instance> {
    instances_at(env, adapter, root)?
        .into_iter()
        .find(|i| &i.home == root)
        .ok_or_else(|| Code::NotFound.err("no configuration of this agent at that root"))
}

/// Every instance (default and named native profiles) of `adapter` detected at `root`, with
/// the version the host probed.
pub(super) fn instances_at(
    env: &ServiceEnv,
    adapter: &dyn Adapter,
    root: &PathBuf,
) -> Result<Vec<Instance>> {
    let host = host(env, vec![root.clone()]);
    let scopes = adapter.detect_scope(&host)?;
    let detect = view(env, &scopes, &[])?;
    Ok(env
        .adapters()
        .detect(adapter, &host, &detect, env.guard())?
        .into_iter()
        .filter(|i| &i.home == root)
        .collect())
}

pub(super) fn scan(ctx: &Ctx, params: &Value) -> Result<Value> {
    let mut roots = Vec::new();
    for raw in strings(params, "roots") {
        let root = expand_path(ctx.env, &raw)?;
        checked(ctx.env, &root)?;
        roots.push(root);
    }
    let host = ctx.env.adapters();
    let (mut instances, mut unreachable) = (Vec::new(), Vec::new());
    for id in adapter::builtin_ids() {
        let named = !roots.is_empty();
        let at = if named {
            roots.clone()
        } else {
            host.roots(id)?
        };
        let (found, closed) = found_at(ctx.env, id, at)?;
        instances.extend(found);
        // One that was named is the same for every agent.
        for (at, why) in closed {
            let row = match named {
                true => json!({"path": host.shown(&at), "reason": why}),
                false => json!({"agent": id, "path": host.shown(&at), "reason": why}),
            };
            if !unreachable.contains(&row) {
                unreachable.push(row);
            }
        }
    }
    let says = |i: &Instance| match host.asking(i) {
        true => Some("asking"),
        false => host.silent(i).then_some("no_answer"),
    };
    let silent: Vec<_> = instances.iter().map(says).collect();
    let refused: Vec<Option<Value>> = (instances.iter())
        .map(|i| match host.own_skills(i, ctx.env.guard()) {
            Err(e) if Code::OutOfScope.is(&e) => Ok(e.details),
            other => other.map(|()| None),
        })
        .collect::<Result<_>>()?;
    // What a landing here already uses was the person's choice.
    let ledger = effective_ops::ledger(ctx.env).unwrap_or_default();
    let landed = |i: &Instance| {
        let mut all = ledger.landings.values().map(|l| &l.instance);
        all.any(|l| {
            (&l.agent, &l.home, &l.native_profile) == (&i.agent, &i.home, &i.native_profile)
        })
    };
    let doubts: Vec<Option<&str>> = (instances.iter())
        .map(|i| if landed(i) { Ok(None) } else { host.doubt(i) })
        .collect::<Result<_>>()?;
    let mut out = serde_json::to_value(Scan { instances })?;
    if !unreachable.is_empty() {
        out["unreachable"] = json!(unreachable);
    }
    // Not the same as a version nobody can tell: looking again is all it takes.
    for (n, why) in silent.iter().enumerate() {
        if let Some(why) = why {
            out["instances"][n][*why] = json!(true);
        }
    }
    // An import leaves these out, so whoever ticks them can be told before.
    for (n, why) in refused.into_iter().enumerate() {
        if let Some(why) = why {
            out["instances"][n]["refused"] = why;
        }
    }
    for (n, why) in doubts.into_iter().enumerate() {
        if let Some(why) = why {
            out["instances"][n]["aside"] = json!(why);
        }
    }
    Ok(out)
}

/// What one built-in adapter finds at `roots`, and the places nobody can look at now, with why:
/// those stop nothing else.
#[allow(clippy::type_complexity)]
pub(super) fn found_at(
    env: &ServiceEnv,
    id: &str,
    roots: Vec<PathBuf>,
) -> Result<(Vec<Instance>, Vec<(PathBuf, String)>)> {
    let adapters = env.adapters();
    let (mut found, mut closed) = (Vec::new(), Vec::new());
    for root in roots {
        if let Some(o) = adapters.root_obstacle(&root) {
            closed.push((o.at, o.why));
            continue;
        }
        match detected_by(env, id, root.clone()) {
            Ok(all) => {
                for instance in all {
                    if !found.contains(&instance) {
                        found.push(instance);
                    }
                }
            }
            Err(e) if Code::Io.is(&e) || Code::OutOfScope.is(&e) => {
                let adapter = adapter::builtin(id)?;
                let scopes = adapter.detect_scope(&host(env, vec![root.clone()]))?;
                closed.push(match adapters.in_the_way(&scopes).into_values().next() {
                    Some(o) => (o.at, o.why),
                    None => (root, format!("这里有读不了的内容（{}）", e.message)),
                });
            }
            Err(e) => return Err(e),
        }
    }
    Ok((found, closed))
}

/// What one built-in adapter detects at `root`.
fn detected_by(env: &ServiceEnv, id: &str, root: PathBuf) -> Result<Vec<Instance>> {
    let host = host(env, vec![root]);
    let adapter = adapter::builtin(id)?;
    let scopes = adapter.detect_scope(&host)?;
    let detect = view(env, &scopes, &[])?;
    env.adapters()
        .detect(adapter.as_ref(), &host, &detect, env.guard())
}

/// Where `agent` keeps its configuration unless told otherwise, with each profile there. Its
/// program is not asked anything.
pub(super) fn usual(env: &ServiceEnv, agent: &str) -> Result<Vec<Instance>> {
    let adapter = adapter::builtin(agent)?;
    let host = host(env, Vec::new());
    let scopes = adapter.detect_scope(&host)?;
    // A root that is a link itself is not looked into for profiles.
    let mut out = view(env, &scopes, &[])
        .and_then(|view| adapter.detect(&host, &view))
        .unwrap_or_default();
    out.extend(scopes.into_iter().map(|scope| Instance {
        agent: agent.to_owned(),
        home: scope.root,
        native_profile: None,
        version: None,
        read_only: true,
        skills_home: None,
        skills_with: Vec::new(),
    }));
    Ok(out)
}

/// Whether `agent` has a file of its own on this machine, at its usual root or at one of
/// `roots`: its configuration, or what running it leaves there. A root without one is only a
/// folder, and skills do not count: other tools put them there too.
pub(super) fn configured(env: &ServiceEnv, agent: &str, roots: Vec<PathBuf>) -> Result<bool> {
    let adapter = adapter::builtin(agent)?;
    let usual = adapter.detect_scope(&host(env, Vec::new()))?;
    let usual = usual.into_iter().map(|scope| scope.root);
    for root in usual.chain(roots).collect::<BTreeSet<_>>() {
        checked(env, &root)?;
        let mut instances = instances_at(env, adapter.as_ref(), &root)?;
        instances.push(Instance {
            agent: agent.to_owned(),
            home: root,
            native_profile: None,
            version: None,
            read_only: true,
            skills_home: None,
            skills_with: Vec::new(),
        });
        for instance in &instances {
            let mut scopes = env.adapters().scope(instance)?.read;
            let traces = env.adapters().traces(agent).iter();
            scopes.push(traces.fold(PathScope::new(&instance.home), |s, f| s.file(*f)));
            for scope in scopes {
                for file in &scope.files {
                    let file = scope.root.join(file);
                    env.guard().verify_node(&file)?;
                    match file.symlink_metadata() {
                        Err(e)
                            if matches!(
                                e.kind(),
                                ErrorKind::NotFound | ErrorKind::NotADirectory
                            ) => {}
                        _ => return Ok(true),
                    }
                }
            }
        }
    }
    Ok(false)
}

/// Everything an import request borrows, owned in one place.
struct Source {
    active: Active,
    adapter: Box<dyn Adapter>,
    instance: Instance,
    view: HostView,
    parent: Option<String>,
    layout: String,
    select: Option<Vec<String>>,
    /// Layout IDs in the reviewed parent tree (never the worktree's untracked files).
    layouts: Vec<String>,
    /// What the pending-import record says about `parent` (= `main`).
    pending: Pending,
    /// The worktree is not at `main`, or `main` has the selected layout but `local.toml` is
    /// missing. Only a matching pending record may finish such a state; otherwise it stays
    /// paused.
    inconsistent: bool,
}

impl Source {
    fn open(ctx: &Ctx, params: &Value) -> Result<Self> {
        let active = active(ctx.env)?;
        let root = expand_path(ctx.env, text(params, "root").unwrap_or_default())?;
        checked(ctx.env, &root)?;
        let adapter = adapter::builtin(text(params, "agent").unwrap_or_default())?;
        let instance = instance_at(ctx.env, adapter.as_ref(), &root)?;
        ctx.env.adapters().own_skills(&instance, ctx.env.guard())?;
        let scope = adapter.scope(&instance)?;
        let view = view(ctx.env, &scope.read, &scope.fields)?;
        let staging = trusted_staging(ctx.env, &active.state);
        let parent = staging.head()?;
        let layout = active
            .local
            .as_ref()
            .map_or(DEFAULT_LAYOUT.to_owned(), |l| l.layout.clone());
        let select = params.get("select").map(|_| strings(params, "select"));
        let mut layouts = Vec::new();
        let mut pending = Pending::None;
        let mut inconsistent = false;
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
            inconsistent = at.as_deref() != Some(head.as_str())
                || (active.local.is_none() && layouts.contains(&layout));
            pending = pending_import(ctx.env, &active.state, &staging, head)?;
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
            pending,
            inconsistent,
        })
    }

    /// Why nothing new can be imported now, if anything stops it.
    fn paused(&self, home: &Path) -> Option<Error> {
        match &self.pending {
            Pending::Resumable(record) => Some(interrupted(record, home)),
            Pending::Foreign => Some(
                Code::Blocked
                    .err("an interrupted import is recorded, but the library's latest commit is not the one it made; nothing can be finished automatically")
                    .details(json!({"commit": self.parent})),
            ),
            Pending::None if self.inconsistent => Some(
                Code::Blocked
                    .err("the library's latest commit was not finished by an import on this machine; nothing is imported or published until it is consistent again")
                    .details(json!({"commit": self.parent})),
            ),
            Pending::None => None,
        }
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

/// `~/…` for paths under home, so a message never needs the absolute local path.
pub(super) fn portable(home: &Path, path: &Path) -> String {
    match path.strip_prefix(home) {
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}

/// The interrupted import and how to finish it: the exact request that started it.
fn interrupted(record: &PendingImport, home: &Path) -> Error {
    Code::Blocked
        .err("an import was committed but not finished on this machine; finish it by running that import again with the same agent, root, selection and digest (see details), then preview anew")
        .details(json!({
            "commit": record.commit,
            "agent": record.agent,
            "root": portable(home, &record.root),
            "select": record.select,
            "digest": record.preview,
        }))
}

pub(super) fn preview(ctx: &Ctx, params: &Value) -> Result<Value> {
    let source = Source::open(ctx, params)?;
    if let Some(error) = source.paused(ctx.env.home()) {
        return Err(error);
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
    /// The pending-import record: written before `main` moves (new import) or the one being
    /// finished. Its `layout` is recorded in `local.toml`, its `root` is the only root the
    /// layout may approve.
    record: PendingImport,
}

pub(super) fn commit_prepare(ctx: &Ctx, params: &Value) -> Result<Prepared> {
    let source = Source::open(ctx, params)?;
    let expected = text(params, "preview").unwrap_or_default();
    let agent = text(params, "agent").unwrap_or_default();
    if let Pending::Resumable(record) = &source.pending {
        // Only the request that started the interrupted import may finish it.
        let same = record.agent == agent
            && record.root == source.instance.home
            && record.select == source.select
            && record.preview == expected;
        if !same {
            return Err(interrupted(record, ctx.env.home()));
        }
        let head = source.parent.clone().unwrap_or_default();
        return Ok(Prepared {
            binding: ConfirmationBinding::new(
                "import.commit",
                record.files.iter().map(|f| f.path.clone()).collect(),
                head.clone(),
                expected,
                digest_json(&("finish", &head, &record.root, &record.layout))?,
            ),
            effects: Effects::none(),
            summary: vec![format!(
                "接着做完上次中断的导入（{agent} 的 {}）",
                record.root.display()
            )],
            details: vec![format!("那次导入的提交 {head}")],
            state: Box::new(ImportPlan {
                changes: None,
                head,
                state: source.active.state.clone(),
                record: record.clone(),
            }),
        });
    }
    if let Some(error) = source.paused(ctx.env.home()) {
        return Err(error);
    }
    let layout = source.active.local.is_none().then(|| source.layout.clone());
    // A4 refuses a changed preview (`plan_changed`) and any effect (`blocked`), so what is
    // committed is plain text and needs no confirmation in batch 1.
    let changes = import::commit(&source.request(ctx), expected)
        .map_err(|e| ctx.env.probes().or_silent(e))?;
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
    let mut summary = vec![format!(
        "从 {agent} 的 {} 导入 {} 个文件到知识库，agent 自己的文件不变",
        source.instance.home.display(),
        paths.len()
    )];
    summary.extend(paths.iter().cloned());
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
        details: Vec::new(),
        state: Box::new(ImportPlan {
            head: changes.parent.clone().unwrap_or_default(),
            record: PendingImport::new(
                &source.active.state,
                &changes,
                expected,
                agent,
                &source.instance.home,
                source.select.as_deref(),
                layout.as_deref(),
            ),
            changes: Some(changes),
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

/// Approve the root the new layout's target resolves to, then record the layout in
/// `local.toml`. Validated on the isolated commit tree first. The target must resolve to the
/// root the import read; otherwise nothing is approved, `local.toml` is not written and the
/// machine stays paused. The approval is the landing's identity in the effective ledger (C4)
/// with no entries yet: the import read that root, so applying to it is not a layout change,
/// while every entry still moves only through `local.apply` or a sync round.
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
    if target.home != plan.record.root {
        return Err(Code::Blocked.err(
            "the layout's target is not the configuration root this import read; local.toml is not written",
        ));
    }
    let selection = single::Selection::from_local(&crate::format_v1::parse("local.toml", &text)?)?;
    approve_roots(ctx, tx, &selection, commit, &[target.id])?;
    write_private(ctx.env, &ctx.env.paths().local_toml(), &text)
}

/// Record the landing identity of `ids` in the effective ledger, except those it already holds.
/// A landing that does not resolve here (agent not found) is left unapproved; applying it then
/// needs a local confirmation.
pub(super) fn approve_roots(
    ctx: &Ctx,
    tx: &Tx,
    selection: &single::Selection,
    commit: &str,
    ids: &[String],
) -> Result<()> {
    use crate::v2::{
        contract::Changeset,
        effective::{Landing, Ledger},
        writer::Writer,
    };
    let state = &active(ctx.env)?.state;
    let paths = ctx.env.paths();
    let writer = Writer::new(paths);
    let loaded = Ledger::load(paths, &writer)?;
    let mut next = loaded.ledger.clone();
    // One export and one resolution of the layout, however many landings are new.
    for (instance, mut shape) in targets::landings_at(ctx.env, &tx.lock, state, selection, commit)?
    {
        if !ids.contains(&shape.id) || next.landings.contains_key(&shape.id) {
            continue;
        }
        shape.always.clear();
        shape.on_demand.clear();
        shape.skills.clear();
        shape.mcp.clear();
        next.landings.insert(
            shape.id.clone(),
            Landing {
                instance,
                target: shape,
                commits: Default::default(),
                bound: Default::default(),
            },
        );
    }
    if next.landings.len() == loaded.ledger.landings.len() {
        return Ok(());
    }
    writer.apply(
        &tx.lock,
        &Changeset {
            changes: vec![next.change(paths, &loaded.node)?],
            reverts: None,
            links: Vec::new(),
        },
    )?;
    Ok(())
}

pub(super) fn commit_commit(
    ctx: &Ctx,
    tx: Tx,
    prepared: Prepared,
    _: Option<Confirmation>,
) -> Result<Value> {
    let mut plan: ImportPlan = downcast(prepared)?;
    let staging = trusted_staging(ctx.env, &plan.state);
    let layout = plan.record.layout.clone();
    let commit = match &plan.changes {
        Some(changes) => {
            // The first local.toml is validated with the candidate tree before the commit.
            let creates = layout
                .as_ref()
                .map(|l| format!("layouts/{l}.toml"))
                .filter(|path| changes.paths().any(|p| p == path));
            let local = match (&layout, creates) {
                (Some(layout), Some(_)) => Some(local_toml(&plan.state, layout)?),
                _ => None,
            };
            // The record exists before `main` can move, so an interrupted import is always
            // recognisable, and only by the request that started it.
            plan.record.save(ctx.env)?;
            let commit = match staging.commit_with_local(&tx.lock, changes, local.as_deref()) {
                Ok(commit) => commit,
                Err(e) => {
                    if staging.head()?.as_deref() == Some(plan.head.as_str()) {
                        PendingImport::clear(ctx.env)?;
                    }
                    return Err(e);
                }
            };
            plan.record.commit = Some(commit.clone());
            plan.record
                .save(ctx.env)
                .map_err(|e| at_stage(e, "record", &commit))?;
            commit
        }
        None => plan.head.clone(),
    };
    super::effective_ops::follow(ctx.env, &tx.lock, &commit)
        .map_err(|e| at_stage(e, "checkout", &commit))?;
    if let Some(layout) = &layout {
        if staging
            .files(&commit)?
            .contains_key(&format!("layouts/{layout}.toml"))
        {
            finish_local(ctx, &tx, &staging, &plan, layout, &commit)
                .map_err(|e| at_stage(e, "local", &commit))?;
        }
    }
    PendingImport::clear(ctx.env).map_err(|e| at_stage(e, "record", &commit))?;
    Ok(serde_json::to_value(ImportCommit {
        commit,
        paths: plan.record.files.iter().map(|f| f.path.clone()).collect(),
    })?)
}

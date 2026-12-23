//! B7's source bytes and private inputs stay in the host. The service carries
//! only a selection and digest across the local confirmation boundary.
use super::{
    import_ops::{approve_roots, check_scope, instances_at},
    repo_ops::{approved_remote, downcast, text},
    state::{
        active, check_commit_identity, checked, expand_path, local_toml, trusted_staging,
        write_private, PendingImport, DEFAULT_LAYOUT,
    },
    targets, vendor_ops, Ctx, Prepared, Tx,
};
use crate::{
    v2::{
        adapter::{self, host::AdapterHost},
        contract::{digest_json, Code, Confirmation, RepoBlob, RepoFileChange, TxLock},
        import::batch::{Batch, Preview, Selection, Source},
        layout::single::{self, bind, Conflict, Expansion, ImportedRoot, Role, Status},
        secrets::publish::Vault,
        writer::Writer,
    },
    Result,
};
use serde::Serialize;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

fn invalid() -> crate::Error {
    Code::InvalidParams.err("invalid batch selection or source")
}

/// Review B M1: the layout this machine follows (or `default` on a machine that follows none)
/// binds every imported root to the persona its content is filed under, in the same commit; a
/// machine without `local.toml` then follows that layout.
#[derive(Debug, Clone)]
struct Landings {
    layout: String,
    /// Bindings this batch adds to the layout.
    added: Vec<String>,
    /// Landings of existing bindings that get the persona they were missing.
    filled: Vec<String>,
    /// Landings that are new here: of added bindings and of added profiles.
    fresh: Vec<String>,
    /// Existing bindings that say something else. The batch waits until they are settled.
    conflicts: Vec<Conflict>,
    /// No `local.toml` yet: the batch selects `layout` on this machine.
    selects: bool,
    /// The layout as it will be on this machine.
    planned: Expansion,
    sources: Vec<SourceView>,
    /// What was found for each third-party skill the person named a folder for.
    vendors: Vec<Value>,
}

/// What the preview says about one ticked root.
#[derive(Debug, Clone, Serialize)]
struct SourceView {
    agent: String,
    root: String,
    native_profile: Option<String>,
    /// The persona set its content is suggested for; `None`: common only.
    persona: Option<String>,
    from: PersonaFrom,
    /// Every profile of the agent reads this root, so it cannot belong to one persona.
    shared: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum PersonaFrom {
    /// The caller said so.
    Chosen,
    /// The layout on this machine binds the root already.
    Layout,
    /// Named after the native profile.
    Profile,
    None,
}

/// Where one chosen entry lands on this machine once the batch is applied.
#[derive(Debug, Serialize)]
struct Reach<'a> {
    key: &'a str,
    id: &'a str,
    set: &'a str,
    only: &'a [String],
    targets: Vec<&'a str>,
}

impl Landings {
    /// A landing takes the common set and its own persona; the persona increment of a shared
    /// root leaves the common entries to the root. Landings that wait or are paused count as
    /// nothing written.
    fn reach<'a>(&'a self, p: &'a Preview, common: &str) -> Vec<Reach<'a>> {
        p.choices
            .iter()
            .map(|(key, choice)| Reach {
                key,
                id: &choice.id,
                set: &choice.set,
                only: &choice.only,
                targets: self
                    .planned
                    .landings
                    .iter()
                    .filter(|l| l.status == Status::Ready)
                    .filter(|l| choice.only.is_empty() || choice.only.contains(&l.agent))
                    .filter(|l| {
                        if choice.set == common {
                            !matches!(l.role, Role::ProfileIncrement { .. })
                        } else {
                            l.target.as_ref().and_then(|t| t.persona.as_deref())
                                == Some(choice.set.as_str())
                        }
                    })
                    .map(|l| l.id.as_str())
                    .collect(),
            })
            .collect()
    }
}

/// `~/…` for a root under home; a root elsewhere has no portable target.
fn portable(home: &Path, root: &Path) -> Option<String> {
    let rest = root.strip_prefix(home).ok()?;
    let rest = rest.to_str()?;
    (!rest.is_empty()).then(|| format!("~/{rest}"))
}

fn with_batch<T>(
    ctx: &Ctx,
    params: &Value,
    f: impl FnOnce(&Batch<'_>, &Selection, &str, &str, &Landings) -> Result<T>,
) -> Result<T> {
    let env = ctx.env;
    let active = active(env)?;
    let record = &active.state;
    if PendingImport::load(env, record)?.is_some() {
        return Err(Code::Blocked.err("finish the pending single-source import first"));
    }
    let s = trusted_staging(env, record);
    let head = s.head()?.ok_or_else(invalid)?;
    let live = s.worktree_head(&record.repo)?.ok_or_else(invalid)?;
    check_commit_identity(&s, &head, record)?;
    check_commit_identity(&s, &live, record)?;
    // C2 may already have created the recovery envelope in staging. Never
    // substitute a newer, unreviewed set or skill for the user's active copy.
    if head != live
        && (!s.ancestor(&live, &head)?
            || s.changed(&live, &head)?
                .iter()
                .any(|p| !p.starts_with("secrets/")))
    {
        return Err(Code::Blocked.err("review the active library before importing"));
    }
    let entries = s.approved_entries(&live)?;
    let view = active.library.reviewed(&entries)?;
    let layout = active
        .local
        .as_ref()
        .map_or(DEFAULT_LAYOUT.to_owned(), |l| l.layout.clone());
    let path = format!("layouts/{layout}.toml");
    let existing = s
        .show(&head, &path)?
        .map(|bytes| String::from_utf8(bytes).map_err(|_| invalid()))
        .transpose()?;
    let machine = match &active.local {
        Some(local) => local.selection.clone(),
        None => single::Selection::new(&layout)?,
    };
    let rules = targets::rules();
    let common = active.library.common();
    let mut sources = vec![];
    let mut views = vec![];
    let mut roots = vec![];
    let mut selected = BTreeSet::new();
    for source in params["sources"].as_array().ok_or_else(invalid)? {
        let root = expand_path(env, text(source, "root").ok_or_else(invalid)?)?;
        checked(env, &root)?;
        let agent = text(source, "agent").ok_or_else(invalid)?;
        let adapter = adapter::builtin(agent)?;
        let profile = text(source, "native_profile");
        let instance = instances_at(env, adapter.as_ref(), &root)?
            .into_iter()
            .find(|i| i.native_profile.as_deref() == profile)
            .ok_or_else(|| {
                Code::NotFound.err("no matching native instance at the selected root")
            })?;
        if !selected.insert((agent, root.clone(), profile)) {
            return Err(invalid());
        }
        for scope in adapter.scope(&instance)?.read {
            check_scope(env, &scope)?;
        }
        let home = portable(env.home(), &root);
        let shared = rules.shared_instructions.contains(agent);
        let mut imported = ImportedRoot {
            agent: agent.to_owned(),
            home: home.clone().unwrap_or_default(),
            root,
            native_profile: profile.map(str::to_owned),
            persona: None,
            shared,
        };
        // Said by the person, else what the layout binds, else the profile's own name.
        let (persona, from) = if let Some(set) = text(source, "persona") {
            ((set != common).then(|| set.to_owned()), PersonaFrom::Chosen)
        } else if let Some(set) = bind::bound_set(
            &layout,
            existing.as_deref(),
            env.home(),
            &machine,
            &imported,
        )?
        .flatten()
        {
            (Some(set), PersonaFrom::Layout)
        } else if let Some(name) = profile.filter(|name| *name != common) {
            (Some(name.to_owned()), PersonaFrom::Profile)
        } else {
            (None, PersonaFrom::None)
        };
        imported.persona = persona.clone();
        views.push(SourceView {
            agent: agent.to_owned(),
            root: home
                .clone()
                .unwrap_or_else(|| imported.root.display().to_string()),
            native_profile: imported.native_profile.clone(),
            persona: persona.clone(),
            from,
            shared: shared && profile.is_none(),
        });
        if home.is_some() {
            roots.push(imported);
        }
        sources.push(Source { instance, persona });
    }
    let choices: Selection = match params.get("choices") {
        Some(v) => serde_json::from_value(v.clone()).map_err(|_| invalid())?,
        None => Selection::new(),
    };
    let remote = s.remote()?;
    if let Some(url) = &remote {
        approved_remote(ctx, record, url)?;
    }
    let context = digest_json(&(Vault::open(env)?.import_context()?, &live))?;
    let bound = single::bind_roots(&layout, existing.as_deref(), env.home(), &machine, &roots)?;
    let text = bound.text.clone().or_else(|| existing.clone());
    let personas = match &text {
        Some(text) => bind::bound_sets(&layout, text)?,
        None => BTreeSet::new(),
    };
    let planned = match &text {
        Some(text) => {
            let spec = crate::format_v1::parse(&path, text)?;
            // Sets of this commit's choices exist by the time the layout is read.
            let known =
                |set: &str| personas.contains(set) || view.contains(&format!("sets/{set}.toml"));
            single::expand::expand_spec(
                &spec,
                &layout,
                (common, &known),
                env.home(),
                &machine,
                &rules,
            )?
        }
        None => Expansion {
            layout: layout.clone(),
            state: single::LayoutState::Active,
            vars: BTreeMap::new(),
            unresolved: BTreeSet::new(),
            landings: vec![],
            notices: vec![],
        },
    };
    let layout_change = match bound.text {
        Some(text) => Some(RepoFileChange {
            before: s.approved_entries(&head)?.get(&path).cloned(),
            path,
            after: Some(RepoBlob::text(text)),
        }),
        None => None,
    };
    let granted = vendor_ops::granted(ctx, params)?;
    let landings = Landings {
        layout,
        added: bound.added,
        filled: bound.filled,
        fresh: bound.landings,
        conflicts: bound.conflicts,
        selects: active.local.is_none(),
        planned,
        sources: views,
        vendors: granted.views,
    };
    let host = AdapterHost::new(env.home());
    let ownership = Writer::new(env.paths()).ownership()?;
    let batch = Batch {
        host: &host,
        library: &view,
        parent: &head,
        sources: &sources,
        ownership: &ownership,
        // No implicit external path grants or vendor provenance from RPC: only the folders this
        // request names, one by one, and never for a caller that is not the person.
        trusted: &[],
        vendors: &granted.checkouts,
        capacity: u64::MAX,
        guard: env.guard(),
        layout: layout_change.as_ref(),
        personas: &personas,
    };
    f(&batch, &choices, &context, &live, &landings)
}

fn inspect(ctx: &Ctx, params: &Value) -> Result<(Preview, Landings, String)> {
    with_batch(ctx, params, |batch, choices, binding, _, landings| {
        Ok((
            batch.preview_for(choices, binding)?,
            landings.clone(),
            batch.library.library().common().to_owned(),
        ))
    })
}

fn landing_view(p: &Preview, l: &Landings) -> Value {
    let writes = p
        .changes
        .iter()
        .any(|c| c.path == format!("layouts/{}.toml", l.layout));
    json!({
        "layout": l.layout,
        "targets": if writes { l.added.clone() } else { Vec::new() },
        "filled": if writes { l.filled.clone() } else { Vec::new() },
        "selects": writes && l.selects,
        "conflicts": l.conflicts,
        "landings": l.planned.landings.iter().map(|landing| {
            let bound = landing.target.as_ref();
            json!({
                "id": landing.id,
                "agent": landing.agent,
                "native_profile": bound.and_then(|t| t.native_profile.as_deref()),
                "persona": bound.and_then(|t| t.persona.as_deref()),
                "status": landing.status,
            })
        }).collect::<Vec<_>>(),
    })
}

pub(super) fn preview(ctx: &Ctx, params: &Value) -> Result<Value> {
    let (p, landings, common) = inspect(ctx, params)?;
    let mut out = serde_json::to_value(&p)?;
    out["layout"] = landing_view(&p, &landings);
    out["sources"] = serde_json::to_value(&landings.sources)?;
    out["vendors"] = json!(landings.vendors);
    out["reach"] = serde_json::to_value(landings.reach(&p, &common))?;
    Ok(out)
}

pub(super) fn prepare(ctx: &Ctx, params: &Value) -> Result<Prepared> {
    let (p, landings, common) = inspect(ctx, params)?;
    if text(params, "preview") != Some(p.digest.as_str()) {
        return Err(Code::PlanChanged.err("batch changed, preview the selection again"));
    }
    if p.choices.is_empty() {
        return Err(invalid());
    }
    if !landings.conflicts.is_empty() {
        return Err(Code::Blocked
            .err(
                "the layout already binds some of these roots to something else; change the \
                 persona of the source or the layout first, nothing is overwritten",
            )
            .details(json!({"layout": landings.layout, "conflicts": landings.conflicts})));
    }
    let remote = super::state::staging(ctx.env)
        .remote()?
        .ok_or_else(|| Code::Blocked.err("approve a remote before publishing a batch"))?;
    let mut summary = vec![format!(
        "向已批准的远端 {remote} 发布 {} 项，原生文件不变",
        p.choices.len()
    )];
    let reach = landings.reach(&p, &common);
    for row in p.items.iter().filter(|r| p.choices.contains_key(&r.key)) {
        let choice = &p.choices[&row.key];
        let mode = if choice.encrypt {
            "整项加密"
        } else {
            "保留普通内容"
        };
        summary.push(format!(
            "{} → {} / {}，{mode}，摘要 {}",
            row.id, choice.set, choice.id, row.sha256
        ));
        if !choice.only.is_empty() {
            summary.push(format!("只给 {}", choice.only.join("、")));
        }
        let targets = reach
            .iter()
            .find(|r| r.key == row.key)
            .map(|r| r.targets.join("、"))
            .unwrap_or_default();
        summary.push(if targets.is_empty() {
            "这台电脑上没有会装它的落点，只存进知识库".into()
        } else {
            format!("会装到 {targets}")
        });
        for source in &row.sources {
            summary.push(format!(
                "{}，来源 {}",
                source.agent,
                source.source.path.display()
            ));
        }
        for pin in &row.pins {
            summary.push(format!(
                "第三方技能，来自 {} 的 {}（{}），提交 {}，许可 {}",
                pin.repo, pin.subdir, pin.variant, pin.commit, pin.license
            ));
        }
        for field in &row.secrets {
            summary.push(format!(
                "{} → {:?}",
                field.field, choice.secrets[&field.key]
            ));
        }
        summary.extend(row.warnings.iter().cloned());
    }
    let layout = landing_view(&p, &landings);
    if layout["filled"].as_array().is_some_and(|t| !t.is_empty()) {
        summary.push(format!(
            "布局 {} 里这些目标补上缺的人格：{}",
            landings.layout,
            landings.filled.join("、")
        ));
    }
    if let Some(targets) = layout["targets"].as_array().filter(|t| !t.is_empty()) {
        let ids: Vec<&str> = targets.iter().filter_map(Value::as_str).collect();
        summary.push(format!(
            "布局 {} 新增目标：{}（按勾选的根生成，接入这些目标不算布局变更）",
            landings.layout,
            ids.join("、")
        ));
        if landings.selects {
            summary.push(format!(
                "本机开始使用布局 {}（写入 local.toml）",
                landings.layout
            ));
        }
    }
    Ok(Prepared {
        binding: p.binding,
        effects: p.effects,
        summary,
        state: Box::new(params.clone()),
    })
}

pub(super) fn commit(
    ctx: &Ctx,
    tx: Tx,
    prepared: Prepared,
    proof: Option<Confirmation>,
) -> Result<Value> {
    let params: Value = downcast(prepared)?;
    let proof =
        proof.ok_or_else(|| Code::NeedsLocalConfirmation.err("review this batch locally"))?;
    with_batch(ctx, &params, |batch, choices, context, live, landings| {
        let mut commit = None;
        let outcome = batch.store_for(
            &tx.lock,
            choices,
            &proof,
            Some(context),
            |change, private| {
                commit = Some(Vault::open(ctx.env)?.publish_import(&tx.lock, change, private)?);
                Ok(())
            },
        )?;
        let mut layout = Value::Null;
        if let Some(oid) = &commit {
            finish(ctx, &tx.lock, live, oid)?;
            layout = land(ctx, &tx, landings, oid).map_err(|e| {
                let mut details = e.details.clone().unwrap_or_else(|| json!({}));
                details["published"] = json!(true);
                details["commit"] = json!(oid);
                details["next"] =
                    json!("the batch is published; select the layout with layout.select to finish");
                e.details(details)
            })?;
        }
        Ok(
            json!({"commit":commit,"published":outcome.published,"incomplete":outcome.incomplete,"layout":layout}),
        )
    })
}

/// After the batch commit is checked out: select the layout on a machine that followed none,
/// then record each added target's landing identity (the import read those roots, so applying
/// to them is not a layout change; every entry still moves only through apply or a sync round).
fn land(ctx: &Ctx, tx: &Tx, landings: &Landings, oid: &str) -> Result<Value> {
    let record = super::state::RepoState::load(ctx.env)?.ok_or_else(invalid)?;
    let s = trusted_staging(ctx.env, &record);
    if !s
        .files(oid)?
        .contains_key(&format!("layouts/{}.toml", landings.layout))
    {
        return Ok(Value::Null);
    }
    let selection = match active(ctx.env)?.local {
        Some(local) => local.selection,
        None if landings.selects => {
            let text = local_toml(&record, &landings.layout)?;
            s.validate_local(&tx.lock, oid, &text)?;
            write_private(ctx.env, &ctx.env.paths().local_toml(), &text)?;
            single::Selection::from_local(&crate::format_v1::parse("local.toml", &text)?)?
        }
        None => return Ok(Value::Null),
    };
    if selection.layout.as_deref() == Some(landings.layout.as_str()) {
        approve_roots(ctx, tx, &selection, oid, &landings.fresh)?;
    }
    Ok(json!({
        "layout": landings.layout,
        "targets": landings.added,
        "filled": landings.filled,
        "selected": landings.selects,
    }))
}

fn finish(ctx: &Ctx, lock: &TxLock, live: &str, oid: &str) -> Result<()> {
    let record = super::state::RepoState::load(ctx.env)?.ok_or_else(invalid)?;
    let s = trusted_staging(ctx.env, &record);
    if s.head()?.as_deref() != Some(oid) || s.worktree_head(&record.repo)?.as_deref() != Some(live)
    {
        return Err(Code::ExternalChange
            .err("批次已发布，本机检出已改变，请核对")
            .details(json!({"published":true,"commit":oid})));
    }
    s.checkout(lock, &record.repo, oid).map_err(|e| {
        Code::ExternalChange
            .err("批次已发布，本机检出未完成，请核对原文件")
            .details(json!({"published":true,"commit":oid,"checkout_error":e.code}))
    })
}

//! B7's source bytes and private inputs stay in the host. The service carries
//! only a selection and digest across the local confirmation boundary.
use super::{
    import_ops::{approve_root, check_scope, instances_at},
    repo_ops::{approved_remote, downcast, text},
    state::{
        active, check_commit_identity, checked, expand_path, local_toml, trusted_staging,
        write_private, PendingImport, DEFAULT_LAYOUT,
    },
    Ctx, Prepared, Tx,
};
use crate::{
    v2::{
        adapter::{self, host::AdapterHost},
        contract::{digest_json, Code, Confirmation, RepoBlob, RepoFileChange, TxLock},
        import::batch::{Batch, Destination, Preview, Selection, Source},
        layout::single::{self, ImportedRoot},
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

/// Where this machine's library can store a batch now.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Store {
    /// An approved remote that already holds this library: committed and pushed together.
    Remote(String),
    /// No remote yet, or nothing pushed to it yet: a local commit. A later `sync.run` pushes it,
    /// with the same destination review and full history scan as every first push.
    Local { remote: bool },
}

fn store(ctx: &Ctx) -> Result<Store> {
    let s = super::state::staging(ctx.env);
    Ok(match (s.remote()?, s.anchor()?) {
        (Some(url), Some(_)) => Store::Remote(url),
        (remote, _) => Store::Local {
            remote: remote.is_some(),
        },
    })
}

/// Chosen items this machine cannot store without a private repository, by why. A device-only
/// secret counts too: the repository's secret list names it, and that list is only ever
/// published together with the recipients.
#[derive(Debug, Default, Serialize)]
struct NeedsRemote {
    /// Secrets that would be synchronized as ciphertext.
    synced_secrets: Vec<Value>,
    /// Secrets kept in this device's keychain.
    local_secrets: Vec<Value>,
    /// Notes and skills encrypted as a whole.
    encrypted: Vec<Value>,
}

impl NeedsRemote {
    fn of(p: &Preview) -> Self {
        let mut out = Self::default();
        for row in &p.items {
            let Some(choice) = p.choices.get(&row.key) else {
                continue;
            };
            let item = json!({"key": row.key, "kind": row.kind, "id": choice.id});
            for (route, list) in [
                (Destination::Encrypted, &mut out.synced_secrets),
                (Destination::LocalOnly, &mut out.local_secrets),
            ] {
                let fields: Vec<&str> = row
                    .secrets
                    .iter()
                    .filter(|f| choice.secrets.get(&f.key) == Some(&route))
                    .map(|f| f.field.as_str())
                    .collect();
                if !fields.is_empty() {
                    let mut item = item.clone();
                    item["fields"] = json!(fields);
                    list.push(item);
                }
            }
            if choice.encrypt {
                out.encrypted.push(item);
            }
        }
        out
    }

    fn kinds(&self) -> [(&'static str, &[Value]); 3] {
        [
            ("要同步的密钥", &self.synced_secrets),
            ("仅本机的密钥", &self.local_secrets),
            ("要加密的内容", &self.encrypted),
        ]
    }

    fn is_empty(&self) -> bool {
        self.kinds().iter().all(|(_, items)| items.is_empty())
    }

    fn refusal(&self, remote: bool) -> crate::Error {
        let listed: Vec<String> = self
            .kinds()
            .iter()
            .filter(|(_, items)| !items.is_empty())
            .map(|(kind, items)| {
                let ids: Vec<&str> = items.iter().filter_map(|i| i["id"].as_str()).collect();
                format!("{kind}：{}", ids.join("、"))
            })
            .collect();
        let (connect, next) = if remote {
            ("先执行一次 sync.run 完成首次推送", "sync.run")
        } else {
            ("先连接私有仓并完成首次推送", "repo.remote")
        };
        Code::Blocked
            .err(format!(
                "这一批里有内容必须先有私有仓才能保存，什么都没有写入。{}。请{connect}；或者这次不选这几项，让它们只留在本机原来的配置里。",
                listed.join("；")
            ))
            .details(json!({
                "reason": "private_remote_required",
                "needs_remote": self,
                "next": next,
            }))
    }
}

fn invalid() -> crate::Error {
    Code::InvalidParams.err("invalid batch selection or source")
}

/// Review B M1: the layout this machine follows (or `default` on a machine that follows none)
/// gains a target for every imported root it does not bind yet, in the same commit; a machine
/// without `local.toml` then follows that layout.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Landings {
    layout: String,
    /// Target IDs this batch adds to the layout.
    added: Vec<String>,
    /// No `local.toml` yet: the batch selects `layout` on this machine.
    selects: bool,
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
    let mut sources = vec![];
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
        if let Some(home) = portable(env.home(), &root) {
            roots.push(ImportedRoot {
                agent: agent.to_owned(),
                home,
                native_profile: profile.map(str::to_owned),
            });
        }
        for scope in adapter.scope(&instance)?.read {
            check_scope(env, &scope)?;
        }
        sources.push(Source {
            instance,
            persona: text(source, "persona").map(str::to_owned),
        });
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
    let layout = active
        .local
        .as_ref()
        .map_or(DEFAULT_LAYOUT.to_owned(), |l| l.layout.clone());
    let path = format!("layouts/{layout}.toml");
    let existing = s
        .show(&head, &path)?
        .map(|bytes| String::from_utf8(bytes).map_err(|_| invalid()))
        .transpose()?;
    let (layout_change, added) = match single::add_targets(&layout, existing.as_deref(), &roots)? {
        Some((text, added)) => (
            Some(RepoFileChange {
                before: s.approved_entries(&head)?.get(&path).cloned(),
                path,
                after: Some(RepoBlob::text(text)),
            }),
            added,
        ),
        None => (None, Vec::new()),
    };
    let landings = Landings {
        layout,
        added,
        selects: active.local.is_none(),
    };
    let host = AdapterHost::new(env.home());
    let ownership = Writer::new(env.paths()).ownership()?;
    let batch = Batch {
        host: &host,
        library: &view,
        parent: &head,
        sources: &sources,
        ownership: &ownership,
        // No implicit external path grants or vendor provenance from RPC.
        trusted: &[],
        vendors: &BTreeMap::new(),
        capacity: u64::MAX,
        guard: env.guard(),
        layout: layout_change.as_ref(),
    };
    f(&batch, &choices, &context, &live, &landings)
}

fn inspect(ctx: &Ctx, params: &Value) -> Result<(Preview, Landings)> {
    with_batch(ctx, params, |batch, choices, binding, _, landings| {
        Ok((batch.preview_for(choices, binding)?, landings.clone()))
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
        "selects": writes && l.selects,
    })
}

pub(super) fn preview(ctx: &Ctx, params: &Value) -> Result<Value> {
    let (p, landings) = inspect(ctx, params)?;
    let mut out = serde_json::to_value(&p)?;
    out["layout"] = landing_view(&p, &landings);
    // Without a private repository the batch is stored on this machine only, and these items
    // keep it from being stored at all.
    if let Store::Local { .. } = store(ctx)? {
        out["local_only"] = json!({"needs_remote": NeedsRemote::of(&p)});
    }
    Ok(out)
}

pub(super) fn prepare(ctx: &Ctx, params: &Value) -> Result<Prepared> {
    let (p, landings) = inspect(ctx, params)?;
    if text(params, "preview") != Some(p.digest.as_str()) {
        return Err(Code::PlanChanged.err("batch changed, preview the selection again"));
    }
    if p.choices.is_empty() {
        return Err(invalid());
    }
    let mut summary = vec![match store(ctx)? {
        Store::Remote(url) => format!(
            "导入 {} 项到知识库，并推送到私有仓 {url}；agent 自己的文件不变",
            p.choices.len()
        ),
        Store::Local { remote } => {
            let needs = NeedsRemote::of(&p);
            if !needs.is_empty() {
                return Err(needs.refusal(remote));
            }
            format!(
                "导入 {} 项到这台电脑上的知识库，先不推送，agent 自己的文件不变；连上私有仓后，下次同步再推送，推送前会照常核对私有仓并检查全部历史",
                p.choices.len()
            )
        }
    }];
    let mut details = Vec::new();
    for row in p.items.iter().filter(|r| p.choices.contains_key(&r.key)) {
        let choice = &p.choices[&row.key];
        let kind = row.kind.label();
        let stored = match choice.encrypt {
            true => "，整份加密",
            false => "",
        };
        let name = match row.id == choice.id {
            true => format!("{kind}「{}」", row.id),
            false => format!("{kind}「{}」，存成「{}」", row.id, choice.id),
        };
        let sources: Vec<String> = row
            .sources
            .iter()
            .map(|s| format!("{} 的 {}", s.agent, s.source.path.display()))
            .collect();
        summary.push(format!(
            "{name}，放进组合「{}」{stored}；来自 {}",
            choice.set,
            sources.join("、")
        ));
        for field in &row.secrets {
            let kept = match choice.secrets[&field.key] {
                Destination::Encrypted => "加密后存进知识库",
                Destination::LocalOnly => "只存在这台电脑上",
                Destination::Discard => "不导入，以后重新填",
            };
            summary.push(format!(
                "「{}」里 {} 的密钥：{kept}",
                choice.id, field.field
            ));
        }
        summary.extend(
            row.warnings
                .iter()
                .map(|w| format!("「{}」：{w}", choice.id)),
        );
        details.push(format!("{} 的内容摘要 {}", choice.id, row.sha256));
    }
    let layout = landing_view(&p, &landings);
    if let Some(targets) = layout["targets"].as_array().filter(|t| !t.is_empty()) {
        let ids: Vec<&str> = targets.iter().filter_map(Value::as_str).collect();
        summary.push(format!(
            "布局「{}」新增落点：{}",
            landings.layout,
            ids.join("、")
        ));
        if landings.selects {
            summary.push(format!("这台电脑开始用布局「{}」", landings.layout));
        }
    }
    Ok(Prepared {
        binding: p.binding,
        effects: p.effects,
        summary,
        details,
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
        let pushes = matches!(store(ctx)?, Store::Remote(_));
        let mut commit = None;
        let outcome = batch.store_for(
            &tx.lock,
            choices,
            &proof,
            Some(context),
            |change, private| {
                let mut vault = Vault::open(ctx.env)?;
                commit = Some(if pushes {
                    vault.publish_import(&tx.lock, change, private)?
                } else {
                    vault.store_import(&tx.lock, change, &private)?
                });
                Ok(())
            },
        )?;
        let mut layout = Value::Null;
        if let Some(oid) = &commit {
            finish(ctx, &tx.lock, live, oid, pushes)?;
            layout = land(ctx, &tx, landings, oid).map_err(|e| {
                let mut details = e.details.clone().unwrap_or_else(|| json!({}));
                details["published"] = json!(pushes);
                details["commit"] = json!(oid);
                details["next"] =
                    json!("the batch is committed; select the layout with layout.select to finish");
                e.details(details)
            })?;
        }
        Ok(
            json!({"commit":commit,"published":outcome.published && pushes,"incomplete":outcome.incomplete,"layout":layout}),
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
        for id in &landings.added {
            approve_root(ctx, tx, &selection, oid, id)?;
        }
    }
    Ok(json!({"layout": landings.layout, "targets": landings.added, "selected": landings.selects}))
}

fn finish(ctx: &Ctx, lock: &TxLock, live: &str, oid: &str, pushed: bool) -> Result<()> {
    let done = if pushed {
        "批次已发布"
    } else {
        "批次已提交"
    };
    let record = super::state::RepoState::load(ctx.env)?.ok_or_else(invalid)?;
    let s = trusted_staging(ctx.env, &record);
    if s.head()?.as_deref() != Some(oid) || s.worktree_head(&record.repo)?.as_deref() != Some(live)
    {
        return Err(Code::ExternalChange
            .err(format!("{done}，本机检出已改变，请核对"))
            .details(json!({"published":pushed,"commit":oid})));
    }
    s.checkout(lock, &record.repo, oid).map_err(|e| {
        Code::ExternalChange
            .err(format!("{done}，本机检出未完成，请核对原文件"))
            .details(json!({"published":pushed,"commit":oid,"checkout_error":e.code}))
    })
}

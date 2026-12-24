//! `compose.preview` (B1) and `layout.list / preview_switch / select` (B2), wired by D1.
//! Every read comes from the approved library (`targets::Approved`), never the worktree alone.
use super::{
    effective_ops,
    handlers::with_grant_host,
    leaving,
    repo_ops::{self, downcast, text},
    state::{local_toml, trusted_staging, write_private, RepoState},
    targets::{self, Approved},
    Ctx, Prepared, ServiceEnv, Tx,
};
use crate::{
    v2::{
        contract::{
            digest_json, error::Code, Confirmation, ConfirmationBinding, EffectKind, Effects,
        },
        layout::single::{self, select_in_local, Selection},
        secrets::{
            encrypt,
            grants::{self, When},
            publish,
        },
        writer::Writer,
    },
    Result,
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

/// Resolution of each target of the selected layout (or the one named): notes, skills and
/// servers it would receive, where each came from, and the resident and index budget.
pub(super) fn compose_preview(ctx: &Ctx, params: &Value) -> Result<Value> {
    let approved = Approved::load(ctx.env)?;
    let view = approved.opened(ctx.env)?;
    let expansion = approved.expansion(ctx.env, &view)?;
    let encrypted = |id: &str| approved.entries.contains_key(&format!("notes/{id}.md.age"));
    let ids: Vec<String> = match text(params, "target") {
        Some(id) => vec![targets::pick(&expansion, Some(id))?],
        None => expansion.landings.iter().map(|l| l.id.clone()).collect(),
    };
    let mut out = Vec::new();
    for id in ids {
        let row = match targets::compose_landing(&view, &expansion, &id) {
            Ok(c) => {
                let sources: Vec<Value> = c
                    .origins
                    .iter()
                    .map(|o| {
                        json!({
                            "kind": o.source.kind,
                            "id": o.source.id,
                            "set": o.set,
                            "layer": o.source.layer,
                            "required_by": o.required_by,
                        })
                    })
                    .collect();
                let t = &c.target;
                json!({
                    "target": id,
                    "agent": t.agent,
                    "persona": t.persona,
                    "always": t.always.iter().map(|n| &n.id).collect::<Vec<_>>(),
                    "on_demand": t.on_demand.iter().map(|n| {
                        // The path scope is part of the note's text: not shown when encrypted.
                        match encrypted(&n.id) {
                            true => json!({"id": n.id, "encrypted": true}),
                            false => json!({"id": n.id, "when": n.when, "paths": n.paths}),
                        }
                    }).collect::<Vec<_>>(),
                    "manual": t.manual,
                    "skills": t.skills.iter().map(|s| json!({"id": s.id, "install": s.install})).collect::<Vec<_>>(),
                    "mcp": t.mcp.iter().map(|m| &m.id).collect::<Vec<_>>(),
                    "budget": c.budget,
                    "sources": sources,
                    "unreadable": c.unreadable.iter().map(|(id, skill)| json!({"id": id, "why": skill.words(id)})).collect::<Vec<_>>(),
                })
            }
            Err(e) => {
                json!({"target": id, "error": {"code": e.code, "message": e.message, "details": e.details}})
            }
        };
        out.push(row);
    }
    Ok(json!({"layout": expansion.layout, "head": approved.head, "targets": out}))
}

/// Every layout of the approved library and what it would do on this machine.
pub(super) fn layout_list(ctx: &Ctx, _: &Value) -> Result<Value> {
    // A decision this machine still owes does not hide its layouts (review B N2): they are
    // listed from the version it approved. Switching stays refused until it is made.
    let (approved, held_back) = Approved::readable(ctx.env)?;
    let view = approved.view()?;
    let layouts = single::list(
        &view,
        ctx.env.home(),
        &approved.selection(),
        &targets::rules(),
    )?;
    let mut out = json!({"layouts": layouts});
    if let Some(back) = held_back {
        let items = back.ledger.waiting(None);
        let links = leaving::holding(ctx.env, &back)?;
        out["held_back"] = json!({
            "items": items,
            "next": format!("layouts are listed as this machine approved them; before switching, {}", back.ledger.settle(None)),
        });
        if !links.is_empty() {
            out["held_back"]["links"] = json!(links);
            if items.is_empty() {
                out["held_back"]["next"] = json!(leaving::BY_LINKS);
            }
        }
    }
    Ok(out)
}

/// This machine's choices, or none on a machine that follows no layout yet (a device that
/// just joined, or a batch import that stopped before `local.toml`): review A L1 / B M1.
fn current(approved: &Approved) -> Result<Selection> {
    match &approved.active.local {
        Some(_) => Ok(approved.local()?.selection.clone()),
        None => Ok(Selection::none()),
    }
}

fn preview(ctx: &Ctx, approved: &Approved, to: &str) -> Result<single::SwitchPreview> {
    let view = approved.view()?;
    let ownership = Writer::new(ctx.env.paths()).ownership()?;
    let selection = current(approved)?;
    single::preview_switch_with(
        &view,
        ctx.env.home(),
        &selection,
        to,
        &ownership,
        &targets::rules(),
        |gone| {
            let next = selection.with_layout(to)?;
            let fates = leaving::fates(ctx, &approved.opened(ctx.env)?, &next, &ownership, gone)?;
            Ok((fates.retire, fates.kept))
        },
    )
}

/// Targets added, kept and removed by following another layout, and the digest `select` binds.
pub(super) fn preview_switch(ctx: &Ctx, params: &Value) -> Result<Value> {
    let approved = Approved::load(ctx.env)?;
    let to = text(params, "layout").ok_or_else(|| Code::InvalidParams.err("layout is required"))?;
    Ok(serde_json::to_value(preview(ctx, &approved, to)?)?)
}

/// (landing, connection) of what counts as released; nothing when that cannot be told.
fn released(env: &ServiceEnv, when: When) -> BTreeSet<(String, String)> {
    let released = || grants::released_when(env, when);
    let released = with_grant_host(env, "secret.grant", released);
    let released = released.and_then(|released| released).unwrap_or(None);
    let released = released.into_iter().flatten().filter(|(_, counts)| *counts);
    released
        .map(|((target, entry, _), _)| (target, entry))
        .collect()
}

/// What the person has to release again after publishing a new value of the secrets `renewed`,
/// or without them another list of devices, as one line of the confirmation. The releases are
/// judged by the function that judges them afterwards. `None`: nothing was released.
pub(in crate::v2) fn released_again(
    env: &ServiceEnv,
    renewed: Option<&BTreeSet<String>>,
) -> Option<String> {
    let (before, after, first) = match renewed {
        Some(ids) => (When::Now, When::Renewed(ids), "发布以后"),
        None => (When::Trusted, When::Relisted, "做完以后"),
    };
    let mut over = released(env, before);
    if over.is_empty() {
        return None;
    }
    let left = released(env, after);
    over.retain(|one| !left.contains(one));
    let mut places = BTreeMap::<&str, Vec<&str>>::new();
    for (target, entry) in &over {
        places.entry(entry).or_default().push(target);
    }
    let places = places.iter();
    let places = places.map(|(entry, at)| format!("{entry}（{}）", at.join("、")));
    let places = Vec::from_iter(places).join("、");
    (!over.is_empty()).then(|| {
        format!(
            "{first}有 {} 处密钥要重新放行：{places}。在那之前，agent 用的还是文件里现在的值",
            over.len()
        )
    })
}

struct SelectPlan {
    layout: String,
    text: String,
    /// Set when this machine followed no layout: the first `local.toml`, checked against the
    /// approved commit before it is written.
    first: Option<(RepoState, String)>,
    /// The approved commit the round is computed for.
    head: String,
}

/// Switch this machine to another layout from the exact preview the person saw, or pick the
/// first one on a machine that follows none yet (a joined device). `local.toml` changes here
/// (comments and order kept), and the answer lists what now waits for a decision on this
/// machine; the agents' files stay as they are. A target the new layout does not have
/// keeps its files until the person accepts that it leaves with `sync.decide`, or applies the
/// target that takes its place.
pub(super) fn select_prepare(ctx: &Ctx, params: &Value) -> Result<Prepared> {
    let approved = Approved::load(ctx.env)?;
    let to = text(params, "layout").ok_or_else(|| Code::InvalidParams.err("layout is required"))?;
    let expected =
        text(params, "plan").ok_or_else(|| Code::InvalidParams.err("plan is required"))?;
    let local = match &approved.active.local {
        Some(_) => Some(approved.local()?),
        None => None,
    };
    let preview = preview(ctx, &approved, to)?;
    if preview.digest != expected {
        return Err(Code::PlanChanged.err("the layout preview is stale; preview the switch again"));
    }
    let (text, change, first) = match local {
        Some(local) => (
            select_in_local(&local.text, to)?,
            format!("这台电脑改用布局「{to}」，原来用「{}」", local.layout),
            None,
        ),
        None => (
            local_toml(&approved.active.state, to)?,
            format!("这台电脑开始用布局「{to}」，之前没有选过"),
            Some((approved.active.state.clone(), approved.head.clone())),
        ),
    };
    let mut effects = Effects::none();
    // Switching layouts changes what every target of this machine renders: always confirmed.
    effects.push(
        EffectKind::LayoutChange,
        None,
        "决定这台电脑上每个 agent 读到什么",
    );
    let mut summary = vec![change];
    let mut row = |what: &str, ids: Vec<&str>| {
        if !ids.is_empty() {
            summary.push(format!("{what}：{}", ids.join("、")));
        }
    };
    row(
        "新增的落点",
        preview.added.iter().map(|t| t.id.as_str()).collect(),
    );
    row(
        "不再写入的落点，已有的文件先留着",
        preview.removed.iter().map(String::as_str).collect(),
    );
    row(
        "暂时写不了的落点",
        preview.paused.iter().map(|t| t.id.as_str()).collect(),
    );
    let from = local.map(|l| l.layout.as_str());
    // A release counts for the layout it was given in.
    if from.is_some_and(|from| from != to) {
        let now = released(ctx.env, When::Now);
        let then = released(ctx.env, When::Following(to));
        let names = |uses: &[&(String, String)]| {
            let entries: BTreeSet<&str> = uses.iter().map(|(_, entry)| entry.as_str()).collect();
            Vec::from_iter(entries).join("、")
        };
        let kept = |id: &String| preview.kept.iter().any(|k| &k.target.id == id);
        let over: Vec<_> = now.difference(&then).filter(|(id, _)| kept(id)).collect();
        if !over.is_empty() {
            summary.push(format!(
                "切换以后有 {} 处密钥要重新放行：{}。在那之前，agent 文件里原来的密钥还在",
                over.len(),
                names(&over),
            ));
        }
        let back: Vec<_> = then.difference(&now).collect();
        if !back.is_empty() {
            summary.push(format!(
                "以前给布局「{to}」放行过的 {} 处密钥会重新算数，不用再放行：{}",
                back.len(),
                names(&back),
            ));
        }
    }
    summary.push("现在只改这个选择；agent 的文件要到下次应用时才会变".into());
    Ok(Prepared {
        binding: ConfirmationBinding::new(
            "layout.select",
            vec![to.to_owned()],
            digest_json(&(&approved.head, local.map(|l| &l.text)))?,
            to,
            preview.digest.clone(),
        ),
        effects,
        summary,
        details: vec![format!("预览的摘要 {}", preview.digest)],
        state: Box::new(SelectPlan {
            layout: to.to_owned(),
            text,
            first,
            head: approved.head.clone(),
        }),
    })
}

pub(super) fn select_commit(
    ctx: &Ctx,
    tx: Tx,
    prepared: Prepared,
    _: Option<Confirmation>,
) -> Result<Value> {
    let plan: SelectPlan = downcast(prepared)?;
    if let Some((state, head)) = &plan.first {
        trusted_staging(ctx.env, state).validate_local(&tx.lock, head, &plan.text)?;
    }
    write_private(ctx.env, &ctx.env.paths().local_toml(), &plan.text)?;
    // The switch is done, whatever happens here: a listing that fails is reported next to it,
    // and the next sync lists the same.
    let listed = with_grant_host(ctx.env, "sync.run", || {
        effective_ops::listed(ctx.env, &tx.lock, &plan.head)
    });
    let (apply, next) = match listed.and_then(|listed| listed) {
        Ok(report) => (
            report,
            "decide what waits in apply.held with sync.decide; preview and apply a target that is new here with local.plan and local.apply",
        ),
        Err(e) => (
            json!({ "error": e }),
            "the layout is switched, but what it changes here is not worked out yet; run sync.run to list it",
        ),
    };
    Ok(json!({"layout": plan.layout, "apply": apply, "next": next}))
}

/// `library.encrypt`, then one round on what it published: this machine's library moves on at
/// once, so neither its worktree nor what waits for a decision holds the plain text any longer.
/// The entry is encrypted and sent, whatever becomes of that.
pub(super) fn encrypt_commit(
    ctx: &Ctx,
    tx: Tx,
    prepared: Prepared,
    proof: Option<Confirmation>,
) -> Result<Value> {
    let lock = tx.lock;
    let mut out = publish::commit(ctx, tx, prepared, proof)?;
    let Some(commit) = out["commit"].as_str().map(str::to_owned) else {
        return Ok(out);
    };
    let round = with_grant_host(ctx.env, "sync.run", || {
        repo_ops::followed(ctx, lock, &commit)
    });
    let failed = |e: &crate::Error| json!({ "error": e });
    let round = round.and_then(|round| round);
    out["apply"] = round.map_or_else(|e| failed(&e), |mut round| round["apply"].take());
    let why = match out["apply"]["error"]["message"].as_str() {
        None => {
            let ledger = effective_ops::ledger(ctx.env)?;
            let moved = ledger.checkout.as_ref() == Some(&commit);
            (!moved).then(|| "还有改动在等你决定".to_owned())
        }
        Some(why) => Some(why.to_owned()),
    };
    if let Some(why) = why.filter(|_| out["notice"] == encrypt::preview(false)) {
        out["notice"] = json!(encrypt::left_behind(&why));
    }
    Ok(out)
}

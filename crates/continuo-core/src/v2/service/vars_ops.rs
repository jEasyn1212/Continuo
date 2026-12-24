//! `layout.vars / preview_vars / set_vars`: this machine's own values for the variables of a
//! layout, kept in `[vars]` of `local.toml` (core-model 5.3).
//!
//! Setting one is like switching layouts: only `local.toml` changes here, comments and order
//! kept. The preview shows what every landing would become, with the same comparison and the
//! same rows as an edit of the library; what then moves on this machine is listed and waits
//! for `sync.decide` or `local.apply`, by the ordinary tiers.
use super::{
    adapter_ops, effective_ops,
    entry_ops::{self, landings_of, with_main, Edited, Index, Unresolved},
    handlers::with_grant_host,
    names::{LandingNames, Names},
    repo_ops::{downcast, text},
    state::{reviewed_head, write_private},
    targets::{self, Approved},
    Ctx, Prepared, Tx,
};
use crate::{
    v2::{
        contract::{
            digest_json, error::Code, Confirmation, ConfirmationBinding, EffectKind, Effects,
        },
        effects::Slot,
        layout::single::{self, set_vars_in_local, Selection, Variable},
        library::Reviewed,
    },
    Result,
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
};

/// Every variable of a layout (the one this machine follows, unless `layout` names another):
/// the default, this machine's value, what results and who needs it.
pub(super) fn list(ctx: &Ctx, params: &Value) -> Result<Value> {
    // Like `layout.list`: a decision this machine still owes hides nothing.
    let (approved, _) = Approved::readable(ctx.env)?;
    let view = approved.view()?;
    let selection = approved.selection();
    let layout = text(params, "layout")
        .or(selection.layout.as_deref())
        .ok_or_else(|| {
            Code::NotFound.err("no layout is selected on this machine yet; name one with layout")
        })?;
    let vars = variables(ctx, &view, layout, &selection)?;
    Ok(json!({
        "layout": layout,
        "selected": selection.layout.as_deref() == Some(layout),
        "vars": vars,
    }))
}

fn variables(
    ctx: &Ctx,
    view: &Reviewed<'_>,
    layout: &str,
    selection: &Selection,
) -> Result<Vec<Variable>> {
    single::variables(view, layout, ctx.env.home(), selection, &targets::rules())
}

struct Plan {
    layout: String,
    /// `local.toml` afterwards; `None` when nothing changes.
    text: Option<String>,
    head: String,
    /// Each variable the call names, before and after.
    vars: Vec<(Variable, Variable)>,
    binding: ConfirmationBinding,
    effects: Effects,
    summary: Vec<String>,
    details: Vec<String>,
    rows: Vec<Value>,
    unresolved: Vec<Unresolved>,
    /// Among them, those that work now.
    stops: BTreeSet<String>,
}

/// `{name: value}`; `null` takes this machine's value away.
fn wanted(params: &Value) -> Result<BTreeMap<String, Option<String>>> {
    let map = params["vars"].as_object().filter(|m| !m.is_empty());
    let map = map.ok_or_else(|| Code::InvalidParams.err("vars is required"))?;
    map.iter()
        .map(|(name, value)| {
            if !single::variable(name) {
                return Err(Code::InvalidParams
                    .err("a variable name has only letters, digits and _, and starts with no digit")
                    .details(json!({"field": "vars"})));
            }
            let value = value.as_str().map(str::to_owned);
            if value
                .as_ref()
                .is_some_and(|v| v.trim().is_empty() || v.chars().any(char::is_control))
            {
                return Err(Code::InvalidParams
                    .err("a variable is one line of text; use null to remove it")
                    .details(json!({"field": "vars", "variable": name})));
            }
            Ok((name.clone(), value))
        })
        .collect()
}

fn planned(ctx: &Ctx, params: &Value, impact: bool) -> Result<Plan> {
    let changes = wanted(params)?;
    with_main(ctx, true, |main| {
        let local = main.active.choice()?;
        // Like a switch of layouts: not while the active library is kept at an older version.
        let head = reviewed_head(ctx.env, &main.active.state)?;
        let text = set_vars_in_local(&local.text, &changes)?;
        let next = Selection::from_local_toml(&text)?;

        let rows_of = |selection: &Selection| -> Result<BTreeMap<String, Variable>> {
            let rows = variables(ctx, main.view, &local.layout, selection)?;
            Ok(rows.into_iter().map(|v| (v.name.clone(), v)).collect())
        };
        let (old, new) = (rows_of(&local.selection)?, rows_of(&next)?);
        let row = |rows: &BTreeMap<String, Variable>, name: &String| {
            rows.get(name).cloned().unwrap_or_else(|| Variable {
                name: name.clone(),
                ..Variable::default()
            })
        };
        let vars: Vec<(Variable, Variable)> = changes
            .keys()
            .map(|name| (row(&old, name), row(&new, name)))
            .collect();

        let mut before = landings_of(ctx, &local.selection, main.view)?;
        let mut after = landings_of(ctx, &next, main.view)?;
        let mut titles = BTreeMap::new();
        for side in [&before, &after] {
            if let Some(expansion) = &side.expansion {
                titles.extend(adapter_ops::titles(main.view, expansion));
            }
        }
        let called = LandingNames::of(titles.clone());
        let unresolved = after.unresolved(&titles);
        // A landing this machine cannot render afterwards keeps its files and is not written
        // until it can: it is named with the reason, never shown as leaving.
        let ready: BTreeSet<&str> = after.ready.iter().map(|r| r.target.id.as_str()).collect();
        let (stay, gone): (Vec<_>, Vec<_>) = std::mem::take(&mut before.ready)
            .into_iter()
            .partition(|r| ready.contains(r.target.id.as_str()));
        let stops: BTreeSet<String> = gone.into_iter().map(|r| r.target.id).collect();
        before.ready = stay;
        let expansion = after.expansion.take();
        let root = main.view.library().root();
        let mut read = |_, path: &str| Ok(fs::read(root.join(path)).ok());
        let reached = entry_ops::reached(before, after, &called, &mut read)?;

        let summary = summary(&vars, &reached, &unresolved, &stops, &called);
        let mut effects = Effects::none();
        let changed = text != local.text;
        if changed {
            effects.push(
                EffectKind::LayoutChange,
                None,
                "决定这台电脑上 agent 的目录和连接用什么路径",
            );
        }
        let moves: Vec<_> = reached
            .iter()
            .filter(|r| r.touched())
            .map(|r| (&r.id, r.relocated, &r.moved))
            .collect();
        let binding = ConfirmationBinding::new(
            "layout.set_vars",
            changes.keys().cloned().collect(),
            digest_json(&(&head, &local.text))?,
            digest_json(&text)?,
            digest_json(&(&moves, &stops))?,
        );
        let rows = match impact {
            false => Vec::new(),
            true => {
                let names = Names::of(main.view, &Index::new(main.view)?);
                let edited = Edited {
                    view: main.view,
                    root,
                    selection: Some(&next),
                    expansion: expansion.as_ref(),
                    sealing: None,
                    names: &names,
                };
                entry_ops::rows(ctx, main, &edited, &reached, &titles, &mut read)?
            }
        };
        Ok(Plan {
            layout: local.layout.clone(),
            text: changed.then_some(text),
            head,
            vars,
            effects,
            summary,
            details: vec![format!("预览的摘要 {}", binding.digest()?)],
            binding,
            rows,
            unresolved,
            stops,
        })
    })
}

fn summary(
    vars: &[(Variable, Variable)],
    reached: &[entry_ops::Reached],
    unresolved: &[Unresolved],
    stops: &BTreeSet<String>,
    called: &LandingNames,
) -> Vec<String> {
    let at = |id: &str| format!("落点「{}」", called.name(id));
    let mut out = Vec::new();
    for (old, new) in vars {
        let name = &new.name;
        let was = match (&old.local, &old.default) {
            (Some(v), _) => format!("原来是 {v}"),
            (None, Some(v)) => format!("原来用布局里的默认值 {v}"),
            (None, None) => "原来没有值".into(),
        };
        out.push(match (&new.local, &new.default) {
            (local, _) if *local == old.local => format!("变量「{name}」不变"),
            (Some(v), _) => format!("这台电脑的变量「{name}」设成 {v}，{was}"),
            (None, Some(v)) => format!("变量「{name}」改回布局里的默认值 {v}，{was}"),
            (None, None) => format!("去掉变量「{name}」，以后没有值，{was}"),
        });
    }
    let mut touched = false;
    for r in reached.iter().filter(|r| r.touched()) {
        touched = true;
        let home = |side: &Option<targets::Resolved>| {
            side.as_ref().map(|r| r.target.home.display().to_string())
        };
        match (home(&r.before), home(&r.after)) {
            (Some(from), Some(to)) if from != to => out.push(format!(
                "{}改到 {to}；原来 {from} 里由 Continuo 写的内容，应用时会移除",
                at(&r.id)
            )),
            (None, Some(to)) => out.push(format!("{}可以写了，位置是 {to}", at(&r.id))),
            _ => {}
        }
        let mcp: Vec<&str> = r
            .moved
            .iter()
            .filter(|(slot, _)| *slot == Slot::Mcp && r.before.is_some())
            .map(|(_, id)| id.as_str())
            .collect();
        if !mcp.is_empty() {
            out.push(format!(
                "{}里会变的 MCP 连接：{}",
                at(&r.id),
                mcp.join("、")
            ));
        }
    }
    for u in unresolved {
        let missing = u.details.as_ref().and_then(|d| {
            let name = d["variable"].as_str();
            name.or_else(|| d["status"]["missing"][0].as_str())
        });
        let at = at(&u.target);
        out.push(match (stops.contains(&u.target), missing) {
            (true, Some(name)) => {
                format!("{at}会停下，已有的文件先留着：变量「{name}」没有能用的值")
            }
            (true, None) => format!("{at}会停下，已有的文件先留着：{}", u.message),
            (false, Some(name)) => format!("{at}还写不了：缺变量「{name}」"),
            (false, None) => format!("{at}现在就写不了：{}", u.message),
        });
    }
    if !touched && stops.is_empty() {
        out.push("这台电脑上没有落点受影响".into());
    }
    out.push("现在只改这个设置；agent 的文件要到下次应用时才会变".into());
    out
}

/// What the new values would do here, and the digest `set_vars` takes as `plan`.
pub(super) fn preview(ctx: &Ctx, params: &Value) -> Result<Value> {
    let p = planned(ctx, params, true)?;
    let side = |v: &Variable| json!({"local": v.local, "value": v.value});
    let vars: Vec<Value> = p
        .vars
        .iter()
        .map(|(old, new)| {
            json!({
                "name": new.name,
                "default": new.default,
                "before": side(old),
                "after": side(new),
                "targets": new.targets,
                "mcp": new.mcp,
            })
        })
        .collect();
    let unresolved = p
        .unresolved
        .iter()
        .map(|u| {
            let mut row = serde_json::to_value(u)?;
            row["stops"] = json!(p.stops.contains(&u.target));
            Ok(row)
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(json!({
        "layout": p.layout,
        "head": p.head,
        "plan": p.binding.digest()?,
        "unchanged": p.text.is_none(),
        "tier": p.effects.tier(),
        "assurance": (!p.effects.is_empty()).then(|| p.effects.assurance()),
        "effects": p.effects,
        "vars": vars,
        "targets": p.rows,
        "unresolved": unresolved,
    }))
}

pub(super) fn set_prepare(ctx: &Ctx, params: &Value) -> Result<Prepared> {
    let expected =
        text(params, "plan").ok_or_else(|| Code::InvalidParams.err("plan is required"))?;
    let p = planned(ctx, params, false)?;
    if p.binding.digest()? != expected {
        return Err(ctx.env.probes().or_silent(Code::PlanChanged.err(
            "what these variables change is no longer what was previewed; preview them again",
        )));
    }
    Ok(Prepared {
        binding: p.binding.clone(),
        effects: p.effects.clone(),
        summary: p.summary.clone(),
        details: p.details.clone(),
        state: Box::new(p),
    })
}

pub(super) fn set_commit(
    ctx: &Ctx,
    tx: Tx,
    prepared: Prepared,
    _: Option<Confirmation>,
) -> Result<Value> {
    let p: Plan = downcast(prepared)?;
    let vars: Vec<Value> = p
        .vars
        .iter()
        .map(|(_, v)| json!({"name": v.name, "local": v.local, "value": v.value}))
        .collect();
    let mut out =
        json!({"layout": p.layout, "vars": vars, "written": p.text.is_some(), "apply": null});
    let Some(text) = &p.text else {
        return Ok(out);
    };
    write_private(ctx.env, &ctx.env.paths().local_toml(), text)?;
    // As after a switch of layouts: the setting stays, whatever the listing says.
    let listed = with_grant_host(ctx.env, "sync.run", || {
        effective_ops::listed(ctx.env, &tx.lock, &p.head)
    });
    (out["apply"], out["next"]) = match listed.and_then(|listed| listed) {
        Ok(report) => (
            report,
            json!("decide what waits in apply.held with sync.decide; preview and apply a target that is new here with local.plan and local.apply"),
        ),
        Err(e) => (
            json!({ "error": e }),
            json!("the variables are set, but what they change here is not worked out yet; run sync.run to list it"),
        ),
    };
    Ok(out)
}

//! `local.plan`, `local.apply` and `local.rollback` (A6): render the selected layout through
//! its adapter, materialize it against current bytes, and hand the exact change set to the
//! writer. The writer and the lock both come from `ServiceEnv::paths()`.
use super::{
    import_ops::instance_at,
    repo_ops::{downcast, text},
    state::{active, batch_one_gate, checked},
    Ctx, Prepared, Tx,
};
use crate::{
    v2::{
        adapter::{self, transforms},
        contract::{
            api::{Apply, Change, FileSummary, PlanPreview, Rollback},
            digest_json,
            error::Code,
            node_sha256,
            redact::redact,
            Changeset, Confirmation, ConfirmationBinding, Effects, NodeState, Ownership, Receipt,
            Recovery,
        },
        layout::single,
        writer::Writer,
    },
    Result,
};
use serde_json::Value;
use std::collections::BTreeSet;

/// The plan of the selected layout's only target, as `local.plan` shows it and `local.apply`
/// recomputes it.
struct NativePlan {
    preview: PlanPreview,
    binding: ConfirmationBinding,
    changes: Changeset,
}

fn writer(ctx: &Ctx) -> Writer {
    Writer::new(ctx.env.paths())
}

/// `before` of a native binding: each path's current node digest plus its recorded ownership.
fn before_digest(changes: &Changeset, owned: &Ownership) -> Result<String> {
    let state: Vec<_> = changes
        .changes
        .iter()
        .map(|c| (&c.path, node_sha256(&c.before), owned.get(&c.path)))
        .collect();
    digest_json(&state)
}

/// Every native path must pass the physical check before it is written.
fn check_nodes(ctx: &Ctx, changes: &Changeset) -> Result<()> {
    for c in &changes.changes {
        ctx.env.check_path(&c.path)?;
        ctx.env.guard().verify_node(&c.path)?;
    }
    Ok(())
}

fn native_plan(ctx: &Ctx, params: &Value) -> Result<NativePlan> {
    let env = ctx.env;
    let active = active(env)?;
    let local = active.local.as_ref().ok_or_else(|| {
        Code::NotFound.err("no layout is selected on this machine yet; import first")
    })?;
    let target = single::resolve(&active.library, &local.layout, env.home(), &local.vars)?;
    if text(params, "target").is_some_and(|t| t != target.id) {
        return Err(Code::NotFound.err("the selected layout has no such target"));
    }
    checked(env, &target.home)?;
    let adapter = adapter::builtin(&target.agent)?;
    let instance = instance_at(ctx, adapter.as_ref(), &target.home)?;
    let plan = adapter.render(&instance, &target)?;
    if plan.blocked() {
        let items: Vec<_> = plan
            .degradations
            .iter()
            .filter(|d| d.support == crate::v2::contract::Support::Blocked)
            .map(|d| serde_json::json!({"item": d.item, "reason": d.reason}))
            .collect();
        return Err(Code::Blocked
            .err("the plan contains a blocked item; nothing will be written")
            .details(serde_json::json!({"blocked": items})));
    }
    let scope = adapter.scope(&instance)?;
    for s in &scope.write {
        checked(env, &s.root)?;
    }
    let view = crate::v2::contract::ScopedView::new(&scope.write)?;
    let changes = transforms::changeset(&plan, &scope.write, &view)?;
    check_nodes(ctx, &changes)?;
    let owned = writer(ctx).ownership()?;
    let mut effects = plan.effects.clone();
    effects.extend(transforms::derive_effects(&changes, &owned));
    let binding = ConfirmationBinding::new(
        "local.apply",
        vec![target.id.clone()],
        before_digest(&changes, &owned)?,
        target.digest()?,
        changes.digest()?,
    );
    let preview = PlanPreview {
        layout: target.layout.clone(),
        targets: vec![target.id.clone()],
        binding: binding.digest()?,
        tier: effects.tier(),
        effects,
        degradations: plan.degradations,
        budget: plan.budget,
        manual_steps: plan.manual_steps,
        files: summaries(&changes),
    };
    Ok(NativePlan {
        preview,
        binding,
        changes,
    })
}

pub(super) fn plan(ctx: &Ctx, params: &Value) -> Result<Value> {
    Ok(serde_json::to_value(native_plan(ctx, params)?.preview)?)
}

struct WritePlan {
    changes: Changeset,
    files: Vec<FileSummary>,
    reverts: Option<String>,
}

fn summary_lines(files: &[FileSummary]) -> Vec<String> {
    files
        .iter()
        .filter(|f| f.change != Change::Unchanged)
        .map(|f| {
            let verb = match f.change {
                Change::Create => "create",
                Change::Modify => "modify",
                Change::Remove => "remove",
                Change::Unchanged => "keep",
            };
            format!("{verb} {}", f.path.display())
        })
        .collect()
}

pub(super) fn apply_prepare(ctx: &Ctx, params: &Value) -> Result<Prepared> {
    let planned = native_plan(ctx, params)?;
    if text(params, "plan").is_some_and(|p| p != planned.preview.binding) {
        return Err(Code::PlanChanged.err("the plan changed since it was previewed; preview again"));
    }
    batch_one_gate(&planned.preview.effects)?;
    Ok(Prepared {
        binding: planned.binding,
        effects: Effects::none(),
        summary: summary_lines(&planned.preview.files),
        state: Box::new(WritePlan {
            changes: planned.changes,
            files: planned.preview.files,
            reverts: None,
        }),
    })
}

fn recovery(tx: &Tx) -> Option<Recovery> {
    (tx.writer.action != Recovery::None).then(|| tx.writer.action.clone())
}

pub(super) fn apply_commit(
    ctx: &Ctx,
    tx: Tx,
    prepared: Prepared,
    _: Option<Confirmation>,
) -> Result<Value> {
    let plan: WritePlan = downcast(prepared)?;
    let receipt = writer(ctx).apply(&tx.lock, &plan.changes)?;
    Ok(serde_json::to_value(Apply {
        writes: receipt.as_ref().map_or(0, |r| r.writes),
        receipt: receipt.map(|r| r.id),
        files: plan.files,
        recovery: recovery(&tx),
    })?)
}

/// Newest receipt that wrote native bytes, is not itself a rollback and was not rolled back;
/// limited to `target` when given.
fn latest_rollbackable(receipts: &[Receipt], target: Option<&str>) -> Result<String> {
    let reverted: BTreeSet<&str> = receipts
        .iter()
        .filter_map(|r| r.reverts.as_deref())
        .collect();
    receipts
        .iter()
        .rev()
        .filter(|r| r.writes > 0 && r.reverts.is_none() && !reverted.contains(r.id.as_str()))
        .find(|r| {
            target.is_none_or(|t| {
                r.entries
                    .iter()
                    .flat_map(|e| &e.fragments)
                    .any(|f| f.readers.iter().any(|reader| reader == t))
            })
        })
        .map(|r| r.id.clone())
        .ok_or_else(|| Code::NotFound.err("nothing to roll back"))
}

pub(super) fn rollback_prepare(ctx: &Ctx, params: &Value) -> Result<Prepared> {
    active(ctx.env)?;
    let writer = writer(ctx);
    let id = match text(params, "receipt") {
        Some(id) => id.to_owned(),
        None => latest_rollbackable(&writer.receipts()?, text(params, "target"))?,
    };
    let changes = writer.rollback_plan(&id)?;
    check_nodes(ctx, &changes)?;
    let owned = writer.ownership()?;
    if changes.is_noop() && !changes.ownership_changed(&owned) {
        return Err(Code::NotFound.err("nothing to roll back"));
    }
    // A rollback restores recorded bytes; it is authorized by its real effects (a deletion of a
    // file the apply created needs local confirmation).
    let effects = transforms::derive_effects(&changes, &owned);
    let files = summaries(&changes);
    Ok(Prepared {
        binding: ConfirmationBinding::new(
            "local.rollback",
            vec![id.clone()],
            before_digest(&changes, &owned)?,
            id.clone(),
            changes.digest()?,
        ),
        effects,
        summary: summary_lines(&files),
        state: Box::new(WritePlan {
            changes,
            files,
            reverts: Some(id),
        }),
    })
}

pub(super) fn rollback_commit(
    ctx: &Ctx,
    tx: Tx,
    prepared: Prepared,
    _: Option<Confirmation>,
) -> Result<Value> {
    let plan: WritePlan = downcast(prepared)?;
    let receipt = writer(ctx)
        .apply(&tx.lock, &plan.changes)?
        .ok_or_else(|| Code::Internal.err("the rollback wrote nothing"))?;
    Ok(serde_json::to_value(Rollback {
        receipt: receipt.id,
        reverted: plan.reverts.unwrap_or_default(),
        writes: receipt.writes,
        files: plan.files,
    })?)
}

fn summaries(changes: &Changeset) -> Vec<FileSummary> {
    changes
        .changes
        .iter()
        .map(|c| FileSummary {
            path: c.path.clone(),
            locator: c.fragments.first().and_then(|f| f.locator.clone()),
            change: match (&c.before, &c.after) {
                _ if c.is_noop() => Change::Unchanged,
                (None, _) => Change::Create,
                (_, None) => Change::Remove,
                _ => Change::Modify,
            },
            before: node_sha256(&c.before),
            after: node_sha256(&c.after),
            diff: if c.is_noop() {
                None
            } else {
                diff(c.before.as_ref(), c.after.as_ref(), &c.path)
            },
        })
        .collect()
}

/// Text of a file node; `Some("")` for an absent node; `None` when the node is not text.
fn text_of(node: Option<&NodeState>) -> Option<&str> {
    match node {
        None => Some(""),
        Some(NodeState::File { content, .. }) => std::str::from_utf8(content).ok(),
        Some(_) => None,
    }
}

/// Largest edit table the line diff builds (lines before × lines after).
const DIFF_CELLS: usize = 4_000_000;
const CONTEXT: usize = 3;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Line {
    Same(usize, usize),
    Del(usize),
    Add(usize),
}

/// Unified diff of two text nodes, passed through `redact`. `None` for non-text or very large
/// inputs.
fn diff(
    before: Option<&NodeState>,
    after: Option<&NodeState>,
    path: &std::path::Path,
) -> Option<String> {
    let (old, new) = (text_of(before)?, text_of(after)?);
    let a: Vec<&str> = old.split_inclusive('\n').collect();
    let b: Vec<&str> = new.split_inclusive('\n').collect();
    if (a.len() + 1).saturating_mul(b.len() + 1) > DIFF_CELLS {
        return None;
    }
    // Longest common subsequence from the end, then walk forward.
    let width = b.len() + 1;
    let mut lcs = vec![0u32; (a.len() + 1) * width];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            lcs[i * width + j] = if a[i] == b[j] {
                lcs[(i + 1) * width + j + 1] + 1
            } else {
                lcs[(i + 1) * width + j].max(lcs[i * width + j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut lines = Vec::new();
    while i < a.len() || j < b.len() {
        if i < a.len() && j < b.len() && a[i] == b[j] {
            lines.push(Line::Same(i, j));
            i += 1;
            j += 1;
        } else if j < b.len()
            && (i == a.len() || lcs[i * width + j + 1] >= lcs[(i + 1) * width + j])
        {
            lines.push(Line::Add(j));
            j += 1;
        } else {
            lines.push(Line::Del(i));
            i += 1;
        }
    }
    let name = path.display();
    let mut out = format!("--- a{name}\n+++ b{name}\n");
    let changed: Vec<usize> = (0..lines.len())
        .filter(|&k| !matches!(lines[k], Line::Same(..)))
        .collect();
    let mut k = 0;
    while k < changed.len() {
        let start = changed[k].saturating_sub(CONTEXT);
        let mut end = changed[k];
        while k < changed.len() && changed[k] <= end + 2 * CONTEXT + 1 {
            end = changed[k];
            k += 1;
        }
        let end = (end + CONTEXT + 1).min(lines.len());
        let hunk = &lines[start..end];
        let (old_start, new_start) = position(&lines[..start]);
        let old_len = hunk.iter().filter(|l| !matches!(l, Line::Add(_))).count();
        let new_len = hunk.iter().filter(|l| !matches!(l, Line::Del(_))).count();
        out.push_str(&format!(
            "@@ -{},{old_len} +{},{new_len} @@\n",
            old_start + usize::from(old_len > 0),
            new_start + usize::from(new_len > 0)
        ));
        for line in hunk {
            let (mark, body) = match *line {
                Line::Same(x, _) => (' ', a[x]),
                Line::Del(x) => ('-', a[x]),
                Line::Add(y) => ('+', b[y]),
            };
            out.push(mark);
            out.push_str(body);
            if !body.ends_with('\n') {
                out.push_str("\n\\ No newline at end of file\n");
            }
        }
    }
    Some(redact(&out))
}

/// Lines of the old and new text before a hunk.
fn position(before: &[Line]) -> (usize, usize) {
    before.iter().fold((0, 0), |(o, n), l| match l {
        Line::Same(..) => (o + 1, n + 1),
        Line::Del(_) => (o + 1, n),
        Line::Add(_) => (o, n + 1),
    })
}

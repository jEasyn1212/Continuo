//! `local.plan`, `local.apply` and `local.rollback` (A6): render the selected layout through
//! its adapter, materialize it against current bytes, and hand the exact change set to the
//! writer. The writer and the lock both come from `ServiceEnv::paths()`.
use super::{
    import_ops::{check_scope, instance_at},
    repo_ops::{downcast, text},
    state::{active, batch_one_gate, checked, reviewed_head, trusted_staging, Landing, Landings},
    Ctx, Prepared, Tx,
};
use crate::{
    v2::{
        adapter::{self, host::HostView, transforms},
        contract::{
            api::{Apply, Change, FileSummary, PlanPreview, Rollback},
            digest_json,
            error::Code,
            node_sha256,
            redact::redact,
            Changeset, Confirmation, ConfirmationBinding, Effects, Fragment, NodeState, Ownership,
            Receipt, Recovery, ResolvedTarget, ScopedView,
        },
        layout::single,
        writer::Writer,
    },
    Result,
};
use serde_json::{json, Value};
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

/// Library files the plan reads must be exactly the reviewed commit's (bytes and executable
/// bit); a hand edit, an untracked file or a missing file in the active worktree is `blocked`.
fn require_reviewed(
    ctx: &Ctx,
    state: &super::state::RepoState,
    head: &str,
    paths: Vec<String>,
) -> Result<()> {
    let differ = trusted_staging(ctx.env, state).unreviewed(&state.repo, head, &paths)?;
    if differ.is_empty() {
        return Ok(());
    }
    Err(Code::Blocked
        .err("the active worktree has changes that were never reviewed; nothing is rendered")
        .details(json!({"paths": differ})))
}

/// The selected layout's only target, from reviewed library bytes only, and checked against
/// this machine's choices: paused targets, unsupported local overrides and approved roots.
fn reviewed_target(ctx: &Ctx, params: &Value) -> Result<ResolvedTarget> {
    let env = ctx.env;
    let active = active(env)?;
    let local = active.local.as_ref().ok_or_else(|| {
        Code::NotFound.err("no layout is selected on this machine yet; import first")
    })?;
    if local.unsupported {
        return Err(Code::Blocked
            .err("local.toml uses a setting this release cannot honour yet; nothing is rendered"));
    }
    let head = reviewed_head(env, &active.state)?;
    let library = &active.library;
    require_reviewed(
        ctx,
        &active.state,
        &head,
        vec![
            "continuo.toml".into(),
            format!("layouts/{}.toml", local.layout),
            format!("sets/{}.toml", library.common()),
        ],
    )?;
    // The common set is reviewed now, so its references name the notes to check before any
    // note is read for rendering.
    let common = library
        .set(library.common())?
        .ok_or_else(|| Code::InvalidFormat.err("missing common set"))?;
    let notes = common
        .always
        .iter()
        .flat_map(|id| [format!("notes/{id}.md"), format!("notes/{id}.md.age")])
        .collect();
    require_reviewed(ctx, &active.state, &head, notes)?;
    let target = single::resolve(library, &local.layout, env.home(), &local.vars)?;
    if text(params, "target").is_some_and(|t| t != target.id) {
        return Err(Code::NotFound.err("the selected layout has no such target"));
    }
    if local.disabled.iter().any(|d| *d != target.id) {
        return Err(
            Code::InvalidFormat.err("local.toml: unknown target (not in the selected layout)")
        );
    }
    if local.disabled.contains(&target.id) {
        return Err(Code::Blocked.err(
            "this target is paused on this machine (local.toml disabled); nothing is written",
        ));
    }
    checked(env, &target.home)?;
    let landing = Landing {
        layout: target.layout.clone(),
        id: target.id.clone(),
        agent: target.agent.clone(),
        home: target.home.clone(),
    };
    if !Landings::load(env, &active.state)?.approves(&landing) {
        return Err(Code::Blocked.err(
            "the target's configuration root was never approved on this machine; import from it first",
        ));
    }
    Ok(target)
}

/// Every file the plan would write must still be readable by the next plan (the same limit as
/// every read view), or a second apply could never prove it has nothing to do.
fn check_readable(changes: &Changeset) -> Result<()> {
    for c in &changes.changes {
        if let Some(NodeState::File { content, .. }) = &c.after {
            if content.len() as u64 > ScopedView::DEFAULT_LIMIT {
                return Err(Code::TooLarge
                    .err("the rendered file would be larger than this machine reads back; nothing was written")
                    .details(json!({"limit": ScopedView::DEFAULT_LIMIT, "size": content.len()})));
            }
        }
    }
    Ok(())
}

/// A note whose text is still in the file outside the managed block is read twice by the
/// agent until takeover (C5) replaces the original with the block. Only text outside the block
/// counts: the markers and the block's own copy never do.
fn duplicate_steps(target: &ResolvedTarget, changes: &Changeset) -> Vec<String> {
    use transforms::marked::{splice, END, START};
    let mut steps = Vec::new();
    for c in &changes.changes {
        let Some(NodeState::File { content, .. }) = &c.after else {
            continue;
        };
        let Ok(text) = std::str::from_utf8(content) else {
            continue;
        };
        let Ok(outside) = splice(Some(text), START, END, None) else {
            continue;
        };
        for note in &target.always {
            let body = note.body.trim();
            if !body.is_empty() && outside.contains(body) {
                steps.push(format!(
                    "原文仍在，接管前会出现重复: the original text of note {} is still in {} outside the managed block, so the agent reads it twice until takeover (C5)",
                    note.id,
                    c.path.display()
                ));
            }
        }
    }
    steps
}

fn native_plan(ctx: &Ctx, params: &Value) -> Result<NativePlan> {
    let env = ctx.env;
    let target = reviewed_target(ctx, params)?;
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
        check_scope(env, s)?;
    }
    let view = HostView::open(&scope.write, &scope.fields)?;
    let changes = transforms::changeset(&plan, &scope.write, view.materializer())?;
    check_nodes(ctx, &changes)?;
    check_readable(&changes)?;
    let owned = writer(ctx).ownership()?;
    // A managed region edited by hand, removed by hand, or present without a record on this
    // machine is never overwritten.
    transforms::check_owned(&plan, &changes, &owned)?;
    let mut effects = plan.effects.clone();
    effects.extend(transforms::derive_effects(&changes, &owned));
    effects.extend(transforms::fragment_effects(&changes, &owned));
    let mut manual_steps = plan.manual_steps;
    manual_steps.extend(duplicate_steps(&target, &changes));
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
        manual_steps,
        files: summaries(&changes, &owned),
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
    let target = text(params, "target");
    let id = match text(params, "receipt") {
        // A named receipt must belong wholly to the named target.
        Some(id) => {
            if let Some(t) = target {
                let receipts = writer.receipts()?;
                let owned = receipts.iter().find(|r| r.id == id).is_some_and(|r| {
                    let mut readers = r
                        .entries
                        .iter()
                        .flat_map(|e| &e.fragments)
                        .flat_map(|f| &f.readers)
                        .peekable();
                    readers.peek().is_some() && readers.all(|reader| reader == t)
                });
                if !owned {
                    return Err(Code::NotFound.err("that receipt does not belong to that target"));
                }
            }
            id.to_owned()
        }
        None => latest_rollbackable(&writer.receipts()?, target)?,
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
    let files = summaries(&changes, &owned);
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

// Structured files can contain account data and credentials anywhere, including on the
// same line as a managed key. Compare ownership records only, including the *old* records
// when rolling back the first write (there may be no fragments left afterwards).
fn managed_keys(before: &[Fragment], after: &[Fragment]) -> Option<String> {
    let keys: BTreeSet<_> = before
        .iter()
        .chain(after)
        .filter_map(|f| f.locator.as_deref())
        .filter(|p| p.starts_with('/'))
        .collect();
    let mut lines = String::new();
    for key in keys {
        let digest = |fragments: &[Fragment]| {
            fragments
                .iter()
                .find(|f| f.locator.as_deref() == Some(key))
                .and_then(|f| f.sha256.clone())
        };
        let (old, new) = (digest(before), digest(after));
        if old != new {
            let mark = match (old, new) {
                (None, _) => '+',
                (_, None) => '-',
                _ => '~',
            };
            lines.push_str(&format!("{mark} {}\n", redact(key)));
        }
    }
    (!lines.is_empty()).then_some(lines)
}

fn summaries(changes: &Changeset, owned: &Ownership) -> Vec<FileSummary> {
    changes
        .changes
        .iter()
        .map(|c| FileSummary {
            path: c.path.clone(),
            locator: c
                .fragments
                .first()
                .and_then(|f| f.locator.as_deref())
                .map(redact),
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
                let previous = owned.get(&c.path).map(Vec::as_slice).unwrap_or_default();
                if previous
                    .iter()
                    .chain(&c.fragments)
                    .any(|f| f.locator.as_deref().is_some_and(|p| p.starts_with('/')))
                {
                    managed_keys(previous, &c.fragments)
                } else {
                    diff(c.before.as_ref(), c.after.as_ref(), &c.path)
                }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::v2::contract::FileChange;

    #[test]
    fn structured_summary_and_first_rollback_only_show_changed_keys() {
        let path = std::path::PathBuf::from("config.json");
        let old = NodeState::file(br#"{"oauthAccount":"account-canary","mcpServers":{"sibling":"Bearer imaginary-value-1234567890"}}"#);
        let new = NodeState::file(br#"{"oauthAccount":"account-canary","mcpServers":{"sibling":"Bearer imaginary-value-1234567890","new":"private-field"}}"#);
        let fragment = Fragment {
            locator: Some("/mcpServers/new".into()),
            sha256: Some("new".into()),
            readers: vec![],
            sources: vec![],
        };
        let mut changes = Changeset {
            changes: vec![FileChange {
                path: path.clone(),
                before: Some(old),
                after: Some(new),
                fragments: vec![fragment.clone()],
            }],
            reverts: None,
        };
        let mut owned = Ownership::new();
        for sign in ["+", "~", "-"] {
            let files = summaries(&changes, &owned);
            assert_eq!(
                files[0].diff.as_deref().unwrap().trim(),
                format!("{sign} /mcpServers/new")
            );
            let output = serde_json::to_string(&files).unwrap();
            for marker in [
                "account-canary",
                "oauthAccount",
                "sibling",
                "imaginary-value",
                "private-field",
            ] {
                assert!(!output.contains(marker));
            }
            owned.insert(path.clone(), changes.changes[0].fragments.clone());
            if sign == "+" {
                changes.changes[0].fragments[0].sha256 = Some("changed".into());
            } else {
                let c = &mut changes.changes[0];
                std::mem::swap(&mut c.before, &mut c.after);
                c.fragments.clear();
                changes.reverts = Some("initial".into());
            }
        }
    }
}

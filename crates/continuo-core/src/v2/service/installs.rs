//! One landing written by itself at an install path several landings read: every Codex profile
//! reads the same skill root (docs/m1-interfaces.md §12.17).
//!
//! Applying all of them together refuses a link and a copy at one path. Applying them one by
//! one has to ask the same, or each would turn around what the last one installed.
use super::{targets, Ctx};
use crate::{
    v2::{
        adapter::{
            host::AdapterHost,
            planner::{self, retire::Users, PhysicalPaths, PlanConflict},
        },
        contract::{Changeset, Code, FileOp, Plan},
        effective::Ledger,
        layout::single::Expansion,
    },
    Result,
};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

/// Something a plan installs anew or in another way, and the other landings in effect that use
/// the same place.
pub(super) struct Shared {
    op: FileOp,
    others: BTreeSet<String>,
}

pub(super) fn shared(target: &str, plan: &Plan, changes: &Changeset, users: &Users) -> Vec<Shared> {
    let writes = |op: &FileOp| {
        let mut changes = changes.changes.iter();
        changes.any(|c| c.path == op.path() && !c.is_noop())
    };
    plan.ops
        .iter()
        .map(|planned| &planned.op)
        .filter(|op| matches!(op, FileOp::Symlink { .. } | FileOp::Dir { .. }) && writes(op))
        .filter_map(|op| {
            let mut others = users.of(op.path(), &None);
            others.remove(target);
            (!others.is_empty()).then(|| Shared {
                op: op.clone(),
                others,
            })
        })
        .collect()
}

/// Refuse to install in one way what another landing has to have in another. What a landing has
/// to have is what the library and the layout say now, so changing all of them is not held up;
/// without a layout to follow it is what this machine approved. One that cannot be worked out
/// keeps the place as it is.
pub(super) fn check(
    ctx: &Ctx,
    target: &str,
    shared: &[Shared],
    ledger: &Ledger,
    expansion: Option<&Expansion>,
) -> Result<()> {
    if shared.is_empty() {
        return Ok(());
    }
    let host = AdapterHost::new(ctx.env.home());
    let library = match expansion {
        Some(_) => Some(targets::Approved::load(ctx.env)?),
        None => None,
    };
    let view = library.as_ref().map(|l| l.opened(ctx.env)).transpose()?;
    let approved = ledger.rendered(ctx.env.paths())?;
    let paths = PhysicalPaths::from_fs();
    let installs = |id: &String| -> Option<Plan> {
        let (instance, was) = approved.iter().find(|(_, t)| &t.id == id)?;
        let mut now = match (expansion, &view) {
            (Some(expansion), Some(view)) => {
                targets::wanted(ctx.env, view, expansion, id, instance).ok()?
            }
            _ => was.clone(),
        };
        now.always.clear();
        now.mcp.clear();
        let plan = host.render(instance, &now).ok()?.plan;
        (!plan.blocked()).then_some(plan)
    };
    let others: BTreeSet<&String> = shared.iter().flat_map(|s| &s.others).collect();
    let others: BTreeMap<&String, Option<Plan>> =
        others.into_iter().map(|id| (id, installs(id))).collect();
    let mut conflicts = Vec::new();
    for Shared { op, others: users } in shared {
        let path = paths.resolve(op.path())?;
        let same_place = |other: &FileOp| paths.resolve(other.path()).is_ok_and(|p| p == path);
        let mut against: BTreeSet<String> = users
            .iter()
            .filter(|id| match &others[id] {
                None => true,
                Some(plan) => plan
                    .ops
                    .iter()
                    .any(|o| planner::is_install_mode_mismatch(&o.op, op) && same_place(&o.op)),
            })
            .cloned()
            .collect();
        if !against.is_empty() {
            against.insert(target.to_owned());
            conflicts.push(PlanConflict::InstallMode {
                path: op.path().to_path_buf(),
                targets: against.into_iter().collect(),
                detail: "targets disagree on symlink vs copy install mode for this shared resource"
                    .into(),
            });
        }
    }
    if conflicts.is_empty() {
        return Ok(());
    }
    Err(Code::Blocked
        .err("another target installs this in another way; nothing will be written")
        .details(json!({
            "conflicts": conflicts,
            "next": "choose one way to install skills for all of these targets, then try again",
        })))
}

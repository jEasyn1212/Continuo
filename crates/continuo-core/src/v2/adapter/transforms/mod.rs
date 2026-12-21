//! Built-in transforms and the materializer (A0) that turns a `Plan` into the byte-level
//! `Changeset` the writer consumes. Intent-level ops are resolved against the current bytes
//! read through the target's `ReadOnlyView`, so a path outside the declared roots fails here,
//! before anything reaches the writer.
//!
//! Batch 1: `marked` (A2). `StructKey` and `PluginBundle` need B3's transforms.
pub mod marked;

use crate::{
    v2::contract::{
        error::Code, not_implemented, Changeset, FileChange, FileOp, NodeKind, NodeState, Plan,
        ReadOnlyView,
    },
    Result,
};
use std::{collections::BTreeSet, path::Path};

/// What `op` leaves at its path, given the node currently there. `None` = absent.
pub fn materialize(op: &FileOp, current: Option<&NodeState>) -> Result<Option<NodeState>> {
    Ok(match op {
        FileOp::WholeFile {
            content,
            executable,
            ..
        } => Some(NodeState::File {
            content: content.clone(),
            executable: *executable,
        }),
        FileOp::Dir { .. } => Some(NodeState::Dir),
        FileOp::Symlink { target, .. } => Some(NodeState::Symlink {
            target: target.clone(),
        }),
        FileOp::Remove { .. } => None,
        FileOp::MarkedBlock {
            start, end, body, ..
        } => {
            let (text, executable) =
                match current {
                    None => (None, false),
                    Some(NodeState::File {
                        content,
                        executable,
                    }) => (
                        Some(std::str::from_utf8(content).map_err(|_| {
                            Code::Blocked.err("marked block target is not UTF-8 text")
                        })?),
                        *executable,
                    ),
                    Some(_) => {
                        return Err(Code::Blocked.err("marked block target is not a regular file"))
                    }
                };
            if text.is_none() && body.is_none() {
                return Ok(None);
            }
            let next = marked::splice(text, start, end, body.as_deref())?;
            Some(NodeState::File {
                content: next.into_bytes(),
                executable,
            })
        }
        FileOp::StructKey { .. } => {
            return Err(not_implemented("adapter::transforms struct_key", "B3"))
        }
        FileOp::PluginBundle { .. } => {
            return Err(not_implemented("adapter::transforms plugin_bundle", "B3"))
        }
    })
}

/// The node currently at `path`, read through the view (symlinks are not followed).
pub fn current_node(view: &dyn ReadOnlyView, path: &Path) -> Result<Option<NodeState>> {
    let Some(stat) = view.stat(path)? else {
        return Ok(None);
    };
    Ok(Some(match stat.kind {
        NodeKind::Dir => NodeState::Dir,
        NodeKind::Symlink => NodeState::Symlink {
            target: stat.link.unwrap_or_default(),
        },
        NodeKind::File => NodeState::File {
            content: view
                .read(path)?
                .ok_or_else(|| Code::ExternalChange.err("file vanished while reading"))?,
            executable: stat.executable,
        },
    }))
}

/// Materialize every op of `plan` against current bytes. One op per path in batch 1; merging
/// several readers' ops on one physical resource is B3's planner.
pub fn changeset(plan: &Plan, view: &dyn ReadOnlyView) -> Result<Changeset> {
    if plan.blocked() {
        return Err(Code::Blocked.err("the plan contains a blocked item; nothing will be written"));
    }
    let mut seen = BTreeSet::new();
    let mut changes = Vec::with_capacity(plan.ops.len());
    for op in &plan.ops {
        let path = op.path();
        if !seen.insert(path.to_path_buf()) {
            return Err(Code::Blocked.err(
                "several operations target one path; shared resource planning is not available yet",
            ));
        }
        let before = current_node(view, path)?;
        let after = materialize(op, before.as_ref())?;
        changes.push(FileChange {
            path: path.to_path_buf(),
            locator: op.locator(),
            readers: vec![plan.target.clone()],
            before,
            after,
        });
    }
    Ok(Changeset { changes })
}

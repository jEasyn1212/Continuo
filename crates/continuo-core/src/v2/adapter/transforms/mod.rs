//! Built-in transforms and the materializer (A0) that turns a `Plan` into the byte-level
//! `Changeset` the writer consumes. Intent-level ops are resolved against the current bytes
//! read through a view built from the instance's write scope, so a path outside that scope
//! fails here, before anything reaches the writer.
//!
//! Each path is written once. Whole-node ops (file, directory, link, removal, bundle) must be
//! alone on their path; fragment ops (marked blocks, structured keys) with distinct locators
//! are folded in plan order, and each leaves one `Fragment` ownership record.
//!
//! Batch 1: `marked` (A2). Batch 2: `structured` and `mcp` (B3). `PluginBundle` is M3.
mod json_splice;
pub mod marked;
pub mod mcp;
pub mod structured;
pub mod swap;

use crate::{
    v2::{
        contract::{
            error::Code, not_implemented, paths::no_file, sha256_hex, view, Changeset, EffectKind,
            Effects, FileChange, FileOp, Fragment, NodeKind, NodeState, Ownership, PathScope, Plan,
            PlanOp, ReadOnlyView, StructFormat,
        },
        secrets::sealed,
    },
    Result,
};
use std::path::Path;

/// Mode of a new or rewritten whole file: an existing file keeps its bits with the execute
/// bits set (where readable) or cleared; `private` drops group and other bits.
fn file_mode(current: Option<&NodeState>, executable: bool, private: bool) -> u32 {
    let base = match current.and_then(NodeState::mode) {
        Some(mode) => mode,
        None => 0o644,
    };
    let mut mode = if executable {
        base | ((base & 0o444) >> 2) | 0o100
    } else {
        base & !0o111
    };
    if private {
        mode &= 0o700;
    }
    mode
}

/// `e` says what a person has to change in a file themselves.
pub(crate) fn in_their_hands(e: &crate::Error) -> bool {
    let details = e.details.as_ref();
    details.is_some_and(|d| {
        [structured::TWICE, structured::HIDDEN]
            .iter()
            .any(|r| d["reason"] == *r)
    })
}

/// The file says once what the member of `op` is; see [`structured::apply`].
pub(crate) fn unambiguous(op: &FileOp, node: Option<&NodeState>) -> Result<()> {
    let FileOp::StructKey {
        format: StructFormat::Yaml,
        path,
        pointer,
        ..
    } = op
    else {
        return Ok(());
    };
    let Some(NodeState::File { content, .. }) = node else {
        return Ok(());
    };
    let text = String::from_utf8_lossy(content);
    let twice = structured::yaml_twice(&text, &structured::parse_pointer(pointer)?);
    twice.map_or(Ok(()), |e| Err(in_file(e, path)))
}

fn in_file(mut e: crate::Error, path: &Path) -> crate::Error {
    if in_their_hands(&e) {
        e.message = format!("{} 的{}", path.display(), e.message);
        if let Some(details) = e.details.as_mut() {
            details["path"] = serde_json::json!(path);
        }
    }
    e
}

/// What `op` leaves at its path, given the node currently there. `None` = absent.
pub fn materialize(op: &FileOp, current: Option<&NodeState>) -> Result<Option<NodeState>> {
    Ok(match op {
        FileOp::WholeFile {
            content,
            executable,
            private,
            ..
        } => Some(NodeState::File {
            content: content.clone(),
            mode: file_mode(current, *executable, *private),
        }),
        FileOp::Dir { .. } => Some(NodeState::Dir),
        FileOp::Symlink { target, .. } => {
            if target.to_str().is_none() || target.as_os_str().is_empty() {
                return Err(Code::OutOfScope.err("link targets must be non-empty UTF-8"));
            }
            Some(NodeState::Symlink {
                target: target.clone(),
            })
        }
        FileOp::Remove { .. } => None,
        FileOp::MarkedBlock {
            path,
            start,
            end,
            body,
        } => {
            let (text, mode) =
                match current {
                    None => (None, 0o644),
                    Some(NodeState::File { content, mode }) => (
                        Some(std::str::from_utf8(content).map_err(|_| {
                            Code::Blocked.err("marked block target is not UTF-8 text")
                        })?),
                        *mode,
                    ),
                    Some(node) => return Err(no_file(path, node)),
                };
            if text.is_none() && body.is_none() {
                return Ok(None);
            }
            let next = marked::splice(text, start, end, body.as_deref())?;
            Some(NodeState::File {
                content: next.into_bytes(),
                mode,
            })
        }
        FileOp::StructKey {
            path,
            format,
            pointer,
            value,
        } => {
            let (text, mode) = match current {
                None => (None, 0o644),
                Some(NodeState::File { content, mode }) => (
                    Some(std::str::from_utf8(content).map_err(|_| {
                        Code::Blocked.err("structured key target is not UTF-8 text")
                    })?),
                    *mode,
                ),
                Some(node) => return Err(no_file(path, node)),
            };
            let next = structured::apply(*format, text, pointer, value.as_ref());
            let Some(next) = next.map_err(|e| in_file(e, path))? else {
                return Ok(None);
            };
            Some(NodeState::File {
                content: next.into_bytes(),
                mode,
            })
        }
        FileOp::PluginBundle { .. } => {
            return Err(not_implemented("adapter::transforms plugin_bundle", "M3"))
        }
    })
}

/// Fragment digest of `op` in the node it produced (rule of `plan::Fragment::sha256`).
pub fn fragment_sha256(op: &FileOp, after: Option<&NodeState>) -> Result<Option<String>> {
    Ok(match op {
        FileOp::MarkedBlock { start, end, .. } => match after {
            Some(NodeState::File { content, .. }) => {
                let text = std::str::from_utf8(content)
                    .map_err(|_| Code::Blocked.err("marked block target is not UTF-8 text"))?;
                marked::extract(text, start, end)?.map(|body| sha256_hex(body.as_bytes()))
            }
            _ => None,
        },
        FileOp::StructKey {
            format, pointer, ..
        } => match after {
            Some(NodeState::File { content, .. }) => {
                let text = std::str::from_utf8(content)
                    .map_err(|_| Code::Blocked.err("structured key target is not UTF-8 text"))?;
                match structured::extract(*format, text, pointer)? {
                    Some(val) => Some(structured::canonical_digest(&val)?),
                    None => None,
                }
            }
            _ => None,
        },
        _ => after.map(NodeState::sha256),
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
            mode: stat.mode,
        },
    }))
}

fn check_path(path: &Path, write: &[PathScope]) -> Result<()> {
    if path.to_str().is_none() {
        return Err(Code::OutOfScope.err("native paths must be UTF-8"));
    }
    if !view::allowed(write, path) {
        return Err(Code::OutOfScope.err("the plan writes outside the adapter's write scope"));
    }
    Ok(())
}

/// Materialize every op of `plan` against current bytes, inside `write` (the instance's write
/// scope). `view` must be built from the same scopes. Merging several *targets'* ops on one
/// physical resource is B3's planner; here every fragment has the single reader `plan.target`.
pub fn changeset<'a>(
    plan: &Plan,
    write: &[PathScope],
    view: impl Into<super::host::MaterializeView<'a>>,
) -> Result<Changeset> {
    let view = view.into();
    if plan.blocked() {
        return Err(Code::Blocked.err("有内容这个 agent 用不了，什么都没写"));
    }
    let mut order: Vec<&Path> = Vec::new();
    let mut groups: Vec<Vec<&PlanOp>> = Vec::new();
    for planned in &plan.ops {
        let path = planned.op.path();
        check_path(path, write)?;
        match order.iter().position(|p| *p == path) {
            Some(i) => groups[i].push(planned),
            None => {
                order.push(path);
                groups.push(vec![planned]);
            }
        }
    }
    let mut changes = Changeset::default();
    for (path, ops) in order.into_iter().zip(groups) {
        if ops.len() > 1 {
            let mut locators: Vec<Option<String>> = ops.iter().map(|p| p.op.locator()).collect();
            if locators.iter().any(Option::is_none) {
                return Err(Code::Blocked
                    .err("a whole-node operation shares its path with another operation"));
            }
            locators.sort();
            locators.dedup();
            if locators.len() != ops.len() {
                return Err(Code::Blocked.err("two operations manage the same region of a file"));
            }
        }
        // Nothing is installed below a link a copy replaces, and the link is not followed.
        let before = match changes.below_link(path) {
            true => None,
            false => view.current(&ops[0].op)?,
        };
        let mut after = before.clone();
        for planned in &ops {
            after = view.apply(&planned.op, after.as_ref())?;
        }
        let mut fragments = Vec::with_capacity(ops.len());
        for planned in &ops {
            fragments.push(Fragment {
                locator: planned.op.locator(),
                sources: planned.sources.clone(),
                readers: vec![plan.target.clone()],
                sha256: fragment_sha256(&planned.op, after.as_ref())?,
                mode: None,
            });
        }
        changes.changes.push(FileChange {
            path: path.to_path_buf(),
            before,
            after,
            fragments,
        });
    }
    Ok(changes)
}

/// Effects the host derives from the final diff, independent of what the adapter reported:
/// deletions, new or changed links, execute bits and executable content, widened permissions
/// (a credential destination when the file was private to its owner, or when everybody on this
/// machine can now read or change it), and fragments gaining readers compared with the recorded
/// `owned` state.
pub fn derive_effects(changes: &Changeset, owned: &Ownership) -> Effects {
    let mut effects = Effects::none();
    for c in &changes.changes {
        let at = c.path.to_str().map(str::to_owned);
        if swap::replaced_with(changes, &c.path) || swap::swept(c) {
            continue;
        }
        if !c.is_noop() {
            match (&c.before, &c.after) {
                (Some(_), None) => {
                    effects.push(EffectKind::Deletion, at.clone(), "删除 agent 的文件")
                }
                (before, Some(NodeState::Symlink { .. })) => {
                    if before.as_ref().is_some_and(NodeState::is_dir) {
                        effects.push(
                            EffectKind::Deletion,
                            at.clone(),
                            "换掉整个目录和里面的全部内容",
                        );
                    }
                    effects.push(
                        EffectKind::ExternalReference,
                        at.clone(),
                        "新建或改掉一个链接",
                    )
                }
                (_, Some(after @ NodeState::File { mode, .. })) => {
                    let before_mode = c.before.as_ref().and_then(NodeState::mode);
                    if after.executable() {
                        if !c.before.as_ref().is_some_and(NodeState::executable) {
                            effects.push(EffectKind::ExecutableBit, at.clone(), "让文件变成可执行");
                        }
                        effects.push(
                            EffectKind::ExecutableContent,
                            at.clone(),
                            "写入可执行的内容",
                        );
                    }
                    if let Some(before) = before_mode {
                        widened(&mut effects, &at, before, *mode, "文件");
                    }
                }
                // What is in a directory is behind its permissions too.
                (Some(NodeState::DirMode { mode: before }), Some(NodeState::DirMode { mode })) => {
                    widened(&mut effects, &at, *before, *mode, "目录")
                }
                _ => {}
            }
            if c.swaps_kind() && !c.checked_swap() {
                effects.push(EffectKind::Unknown, at.clone(), "文件、目录或链接之间互换");
            }
        }
        let recorded = owned.get(&c.path).map(Vec::as_slice).unwrap_or(&[]);
        for fragment in &c.fragments {
            let Some(previous) = recorded.iter().find(|r| r.locator == fragment.locator) else {
                continue;
            };
            // What the person had there themselves is on record for nobody yet: its only reader is
            // no new one.
            if previous.readers.is_empty() && fragment.readers.len() < 2 {
                continue;
            }
            let readers = fragment.readers.iter();
            let more: Vec<&str> = readers
                .filter(|r| !previous.readers.contains(r))
                .map(String::as_str)
                .collect();
            if !more.is_empty() {
                effects.push(
                    EffectKind::VisibilityExpansion,
                    at.clone(),
                    format!("会有更多落点读到这一处：{}", more.join("、")),
                );
            }
        }
    }
    effects
}

/// Permissions other users of this machine gain on a file or directory (`what`).
///
/// A file only its owner could read is where agents keep tokens and auth (`~/.claude.json`,
/// `auth.json`): opening it to other users decides who can read those credentials, so the device
/// owner confirms it (review B M3 recheck F4). So does giving everybody a read or write they did
/// not have, whatever the group could do (N2). Other widenings stay visibility changes.
fn widened(effects: &mut Effects, at: &Option<String>, before: u32, after: u32, what: &str) {
    let gained = after & 0o077 & !before;
    if gained == 0 {
        return;
    }
    effects.push(
        EffectKind::VisibilityExpansion,
        at.clone(),
        format!("放宽了{what}的权限"),
    );
    if before & 0o077 == 0 || gained & 0o006 != 0 {
        effects.push(
            EffectKind::SecretDestination,
            at.clone(),
            format!("这台电脑上的其他账户也能读到或改掉这个{what}，里面可能有密钥"),
        );
    }
}

/// How a hand edit that is in the way is settled.
pub const BY_RECLAIM: &str =
    "先看改了什么、能怎么处理（local.status），处理掉那处手改（local.reclaim），再试一次";

/// Continuo wrote what is there at some time, and this machine has no record of it.
pub const NO_RECORD: &str = "no_record";

/// Every managed region the plan writes must still be what this machine last wrote there,
/// judged per path and locator against the newest recorded fragment:
///
/// * recorded with a digest: the current region must have that digest; a hand edit or a lost
///   region is `external_change` (nothing is overwritten, B8 offers reclaim);
/// * no record, or recorded as removed: the region must be absent; a region this machine has no
///   record of (an old block, another device's block) is `blocked` until C5 can take it over.
///
/// Bytes outside the regions are never judged here; the writer keeps them as they are.
pub fn check_owned(plan: &Plan, changes: &Changeset, owned: &Ownership) -> Result<()> {
    for planned in &plan.ops {
        let path = planned.op.path();
        let Some(change) = changes.changes.iter().find(|c| c.path == path) else {
            continue;
        };
        let locator = planned.op.locator();
        let current = fragment_sha256(&planned.op, change.before.as_ref())?;
        let recorded = owned
            .get(path)
            .and_then(|fragments| fragments.iter().find(|f| f.locator == locator))
            .and_then(|f| f.sha256.clone());
        let at = || serde_json::json!({ "path": path, "locator": locator });
        // A recorded region that already holds exactly what this plan writes converged (a
        // reclaim, or the same edit made on both sides): nothing is overwritten and only its
        // ownership record moves (review B M2).
        let desired = fragment_sha256(&planned.op, change.after.as_ref())?;
        match (recorded, current) {
            (Some(recorded), Some(current)) if recorded == current => {}
            (Some(_), Some(current)) if desired.as_ref() == Some(&current) => {}
            // Another program gave other users permissions on a file kept private because it
            // holds encrypted content: the content is still what was written, and the next
            // write tightens it again.
            (Some(recorded), Some(_))
                if locator.is_none()
                    && change
                        .before
                        .as_ref()
                        .is_some_and(|node| sealed::widened(node, &recorded)) => {}
            (Some(_), Some(_)) => {
                let mut details = at();
                details["next"] = serde_json::json!(BY_RECLAIM);
                return Err(Code::ExternalChange
                    .err("这里被手工改过，和 Continuo 写进去的不一样，所以没有写")
                    .details(details));
            }
            (Some(_), None) => {
                let mut details = at();
                details["next"] = serde_json::json!(BY_RECLAIM);
                let gone = match locator {
                    Some(_) => format!("{} 里由 Continuo 写的那一段", path.display()),
                    None => format!("Continuo 写的 {}", path.display()),
                };
                return Err(Code::ExternalChange
                    .err(format!(
                        "{gone}已经不在了，这次什么都没写；先决定放回去还是不要它"
                    ))
                    .details(details));
            }
            (None, Some(_)) => {
                let mut details = at();
                details["reason"] = serde_json::json!(NO_RECORD);
                return Err(Code::Blocked
                    .err(format!(
                        "{} 里这个位置的内容不是这台电脑上的 Continuo 写的，没有做任何改动",
                        path.display()
                    ))
                    .details(details));
            }
            (None, None) => {}
        }
    }
    Ok(())
}

/// Deletions the host derives from recorded ownership, for an apply (a rollback restores
/// recorded bytes and is judged by `derive_effects` alone): a managed region that disappears
/// or becomes empty, and an entry that a remaining region stops rendering (the last use
/// through a reference).
/// The rendered effects of what a change set actually moves (review B M4). A node moves when it
/// is written or its ownership record changes; a rendered effect is kept when a moving node is
/// at, inside or above its path, and one without a path when anything moves. When nothing moves
/// there is nothing to confirm. Repeats are dropped.
pub fn moving_effects(rendered: &Effects, changes: &Changeset, owned: &Ownership) -> Effects {
    let moving: Vec<&Path> = changes
        .changes
        .iter()
        .filter(|c| {
            let recorded = owned.get(&c.path).map(Vec::as_slice).unwrap_or(&[]);
            !c.is_noop() || recorded != c.fragments.as_slice()
        })
        .map(|c| c.path.as_path())
        .collect();
    if moving.is_empty() {
        return Effects::none();
    }
    Effects(
        rendered
            .0
            .iter()
            .filter(|e| match &e.path {
                None => true,
                Some(p) => {
                    let p = Path::new(p);
                    moving
                        .iter()
                        .any(|m| p == *m || p.starts_with(m) || m.starts_with(p))
                }
            })
            .cloned()
            .collect(),
    )
    .dedup()
}

pub fn fragment_effects(changes: &Changeset, owned: &Ownership) -> Effects {
    let mut effects = Effects::none();
    for c in &changes.changes {
        if swap::replaced_with(changes, &c.path) {
            continue;
        }
        let at = c.path.to_str().map(str::to_owned);
        let recorded = owned.get(&c.path).map(Vec::as_slice).unwrap_or(&[]);
        for previous in recorded.iter().filter(|f| f.sha256.is_some()) {
            let next = c
                .fragments
                .iter()
                .find(|f| f.locator == previous.locator && f.sha256.is_some());
            let Some(next) = next else {
                // A file that goes whole is told by the diff, and may be the agent's own.
                if previous.locator.is_none() && c.before.is_some() && c.after.is_none() {
                    continue;
                }
                effects.push(
                    EffectKind::Deletion,
                    at.clone(),
                    "移除 Continuo 写在这里的整段内容",
                );
                continue;
            };
            for source in &previous.sources {
                let kept = next
                    .sources
                    .iter()
                    .any(|s| s.kind == source.kind && s.id == source.id);
                if !kept {
                    effects.0.push(crate::v2::contract::Effect {
                        kind: EffectKind::Deletion,
                        path: at.clone(),
                        entry: Some(source.id.clone()),
                        detail: "这一条不再写在这里".into(),
                    });
                }
            }
        }
    }
    effects
}

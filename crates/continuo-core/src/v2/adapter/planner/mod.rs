//! B3 · shared-resource planner (core-model 6.4).
//!
//! Merges multiple targets' `Plan`s by **physical path** (resolving symlinked directories such as
//! `~/.claude-personal/skills -> ~/.claude/skills`) and by **fragment locator** (`MarkedBlock` /
//! `StructKey`):
//! - Each physical file is written at most once per `Changeset`.
//! - Compatible shared ops are merged, unioning `readers` and `sources`.
//! - Install-mode conflicts (e.g. `Symlink` vs `Copy` on the same physical skill root) and
//!   content conflicts on the same physical path/locator are **blocked** (`Code::Blocked`).
//! - Persona/project items landing on a physical resource read by additional targets or known
//!   readers emit `EffectKind::VisibilityExpansion` (`Tier::Confirm`), requiring local
//!   confirmation before writing.
//! - Shared resource removals only happen when no enabled target still needs the resource AND
//!   Continuo owns it (`owned`).
//! - `SkillInstall::Copy` ops are expanded from approved `ResolvedSkill::source` copies after
//!   verifying every file's length and SHA-256 against `ResolvedSkill::files`.
pub mod retire;

use crate::{
    v2::{
        adapter::transforms,
        contract::{
            error::Code, sha256_hex, view, Changeset, Degradation, Effect, EffectKind, Effects,
            EntryKind, FileChange, FileOp, Fragment, FragmentSource, Layer, Ownership, PathScope,
            Plan, PlanOp, ReadOnlyView, ResolvedSkill, SkillInstall, Support,
        },
    },
    Result,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Component, Path, PathBuf},
};

/// One target's rendered plan and scopes handed to the shared-resource planner.
#[derive(Debug, Clone)]
pub struct TargetPlan {
    pub target_id: String,
    pub plan: Plan,
    pub write_scope: Vec<PathScope>,
    /// Directories or files this target reads (even when it does not write to them), used to
    /// detect visibility expansion on shared roots and configs.
    pub read_paths: Vec<PathBuf>,
    /// Resolved skills for this target (used to expand `SkillInstall::Copy` directories from
    /// verified sources).
    pub skills: Vec<ResolvedSkill>,
}

/// Another reader (e.g. an inactive agent such as `opencode`) that reads shared paths.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnownReader {
    pub reader: String,
    pub paths: Vec<PathBuf>,
}

/// Resolves logical paths to physical paths (resolving symlinked directories so shared roots
/// collapse to one physical path).
#[derive(Debug, Clone, Default)]
pub struct PhysicalPaths {
    /// Explicit logical prefix -> physical prefix mappings (for pure/in-memory planning).
    aliases: BTreeMap<PathBuf, PathBuf>,
    /// When true, consult the local filesystem (`fs::canonicalize` on the deepest existing
    /// parent directory) without following a final leaf symlink.
    use_fs: bool,
    /// Links the plan replaces by a directory, at their physical paths.
    kept: BTreeSet<PathBuf>,
}

impl PhysicalPaths {
    /// Resolve symlinked parent directories using the real filesystem (never follows the leaf).
    pub fn from_fs() -> Self {
        Self {
            use_fs: true,
            ..Self::default()
        }
    }

    /// Pure in-memory alias resolver (e.g. `/h/.claude-personal/skills` -> `/h/.claude/skills`).
    pub fn from_aliases(aliases: BTreeMap<PathBuf, PathBuf>) -> Self {
        Self {
            aliases,
            ..Self::default()
        }
    }

    /// Plan what goes below `link`, given as [`Self::resolve`] returns it, at its own place: the
    /// plan puts a directory there, and nothing is written where the link leads.
    pub fn keep(&mut self, link: PathBuf) {
        self.kept.insert(link);
    }

    /// Resolve `path` to its physical path. For a file/symlink node, parent directories are
    /// resolved while the leaf name itself stays intact so a managed symlink is replaced at its
    /// own path rather than following through to its target.
    pub fn resolve(&self, path: &Path) -> Result<PathBuf> {
        let norm = normalize_lexical(path)?;
        // Apply longest matching explicit alias prefix first (supports multi-hop aliases up to 8).
        let mut cur = norm;
        for _ in 0..8 {
            let matched = self
                .aliases
                .iter()
                .filter(|(from, _)| cur.starts_with(from))
                .max_by_key(|(from, _)| from.components().count());
            let Some((from, to)) = matched else {
                break;
            };
            if from == to {
                break;
            }
            let rest = cur.strip_prefix(from).expect("starts_with matched");
            cur = if rest.as_os_str().is_empty() {
                to.clone()
            } else {
                to.join(rest)
            };
        }

        if !self.use_fs {
            return Ok(cur);
        }

        // Resolve deepest existing ancestor of the parent directory so the leaf itself is not
        // dereferenced if it is a symlink.
        let Some(parent) = cur.parent() else {
            return Ok(cur);
        };
        let Some(leaf) = cur.file_name() else {
            return Ok(cur);
        };
        if !self.kept.is_empty() {
            for above in parent.ancestors() {
                let (Some(dir), Some(name)) = (above.parent(), above.file_name()) else {
                    break;
                };
                let link = canonicalize_existing_prefix(dir).join(name);
                if self.kept.contains(&link) {
                    let rest = cur.strip_prefix(above).unwrap_or(Path::new(leaf));
                    return Ok(link.join(rest));
                }
            }
        }
        let resolved_parent = canonicalize_existing_prefix(parent);
        Ok(resolved_parent.join(leaf))
    }

    /// Resolve a directory path (used for `read_paths`, where the directory itself may be a
    /// symlink to another directory).
    pub fn resolve_dir(&self, path: &Path) -> Result<PathBuf> {
        let cur = self.resolve(path)?;
        if !self.use_fs {
            return Ok(cur);
        }
        Ok(canonicalize_existing_prefix(&cur))
    }
}

fn normalize_lexical(path: &Path) -> Result<PathBuf> {
    if !path.is_absolute() {
        return Err(Code::OutOfScope.err("planner paths must be absolute"));
    }
    if path.to_str().is_none() {
        return Err(Code::OutOfScope.err("planner paths must be UTF-8"));
    }
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::ParentDir => {
                return Err(Code::OutOfScope.err("planner paths must not contain .."));
            }
            Component::CurDir => {}
            other => out.push(other),
        }
    }
    Ok(out)
}

fn canonicalize_existing_prefix(path: &Path) -> PathBuf {
    let mut existing = path.to_path_buf();
    let mut tail: Vec<std::ffi::OsString> = Vec::new();
    while !existing.exists() {
        let Some(name) = existing.file_name().map(|n| n.to_os_string()) else {
            return path.to_path_buf();
        };
        tail.push(name);
        if !existing.pop() {
            return path.to_path_buf();
        }
    }
    let mut base = fs::canonicalize(&existing).unwrap_or(existing);
    for part in tail.into_iter().rev() {
        base.push(part);
    }
    base
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PlanConflict {
    /// Two targets request incompatible install modes (e.g. symlink vs copy) on the same
    /// physical resource.
    InstallMode {
        path: PathBuf,
        targets: Vec<String>,
        detail: String,
    },
    /// Two targets write different contents or values to the same physical path and locator.
    Content {
        path: PathBuf,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        locator: Option<String>,
        targets: Vec<String>,
        detail: String,
    },
    /// Whole-node op mixed with fragment op on the same physical path.
    NodeKind {
        path: PathBuf,
        targets: Vec<String>,
        detail: String,
    },
    /// Attempt to remove a path Continuo does not own.
    UnownedRemoval {
        path: PathBuf,
        targets: Vec<String>,
        detail: String,
    },
    /// One or more input plans contained a `Support::Blocked` degradation.
    BlockedPlan {
        target: String,
        item: String,
        reason: String,
    },
}

/// Successful merged multi-target plan ready for confirmation and `Writer::apply`.
#[derive(Clone, PartialEq)]
pub struct MergedPlan {
    pub changeset: Changeset,
    pub effects: Effects,
    pub degradations: Vec<Degradation>,
    pub manual_steps: Vec<String>,
    /// Physical path -> every active target and external known reader that reads it.
    pub known_readers: BTreeMap<PathBuf, Vec<String>>,
}

// The writer's before/after nodes may contain credentials, even as a byte array.
impl std::fmt::Debug for MergedPlan {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MergedPlan")
            .field("files", &self.changeset.changes.len())
            .field("effects", &self.effects)
            .finish_non_exhaustive()
    }
}

/// Inspection output returned by `inspect`: either a clean `MergedPlan` or structured conflicts.
#[derive(Debug, Clone)]
pub struct MergeOutcome {
    pub merged: Option<MergedPlan>,
    pub conflicts: Vec<PlanConflict>,
}

/// Internal flattened operation carrying its authoring target and physical path.
#[derive(Debug, Clone)]
struct ResolvedOp {
    target_id: String,
    physical_path: PathBuf,
    op: FileOp,
    sources: Vec<FragmentSource>,
}

/// Merge multiple targets' plans into one physical-path `Changeset` with full conflict checking
/// and visibility-expansion effect reporting. Fails with `Code::Blocked` if any conflict or
/// blocked degradation exists.
pub fn plan<'a>(
    targets: &[TargetPlan],
    known_readers: &[KnownReader],
    resolver: &PhysicalPaths,
    target_view: impl Into<super::host::MaterializeView<'a>>,
    skill_sources: Option<&dyn ReadOnlyView>,
    owned: &Ownership,
) -> Result<MergedPlan> {
    let outcome = inspect(
        targets,
        known_readers,
        resolver,
        target_view,
        skill_sources,
        owned,
    )?;
    if !outcome.conflicts.is_empty() {
        return Err(Code::Blocked
            .err("shared resource planning found conflicts; nothing will be written")
            .details(json!({ "conflicts": outcome.conflicts })));
    }
    Ok(outcome.merged.expect("no conflicts implies a merged plan"))
}

/// Like `plan`, but returns conflicts structurally in `MergeOutcome` instead of failing with
/// `Code::Blocked`, so preview UIs can present every conflict at once.
pub fn inspect<'a>(
    targets: &[TargetPlan],
    known_readers: &[KnownReader],
    resolver: &PhysicalPaths,
    target_view: impl Into<super::host::MaterializeView<'a>>,
    skill_sources: Option<&dyn ReadOnlyView>,
    owned: &Ownership,
) -> Result<MergeOutcome> {
    let target_view = target_view.into();
    let mut conflicts: Vec<PlanConflict> = Vec::new();
    let mut all_degradations: Vec<Degradation> = Vec::new();
    let mut all_manual_steps: Vec<String> = Vec::new();
    let mut effects = Effects::none();

    // 1. Check blocked degradations and gather adapter-reported effects.
    for tp in targets {
        for deg in &tp.plan.degradations {
            all_degradations.push(deg.clone());
            if deg.support == Support::Blocked {
                conflicts.push(PlanConflict::BlockedPlan {
                    target: tp.target_id.clone(),
                    item: deg.item.clone(),
                    reason: deg.reason.clone(),
                });
            }
        }
        all_manual_steps.extend(tp.plan.manual_steps.clone());
        effects.extend(tp.plan.effects.clone());
    }

    // 2. Resolve link leaves first, including links requested by later targets. Resolving
    //    a copy's children first could canonicalize an installed link into its source tree.
    let mut links: BTreeMap<PathBuf, BTreeSet<String>> = BTreeMap::new();
    for tp in targets {
        for planned in &tp.plan.ops {
            check_op_path(planned.op.path(), &tp.write_scope)?;
            if let FileOp::Symlink { path, .. } = &planned.op {
                links
                    .entry(resolver.resolve(path)?)
                    .or_default()
                    .insert(tp.target_id.clone());
            }
        }
    }

    // A link this machine wrote and nobody edited may give way to a copy (`transforms::swap`).
    let owned_link = |path: &Path| -> Result<bool> {
        Ok(target_view
            .node(path)?
            .is_some_and(|node| transforms::swap::owns(owned, path, &node)))
    };
    let link_names: BTreeSet<_> = links.keys().filter_map(|p| p.file_name()).collect();
    let mut incompatible: BTreeMap<PathBuf, BTreeSet<String>> = BTreeMap::new();
    for tp in targets {
        for planned in &tp.plan.ops {
            if matches!(planned.op, FileOp::Remove { .. }) {
                continue;
            }
            let path = planned.op.path();
            // Check parents from the outside in, so even an explicit child op cannot cause
            // us to follow a link before discovering a conflict at its parent.
            for ancestor in path.ancestors().collect::<Vec<_>>().into_iter().rev() {
                let leaf = ancestor == path;
                if leaf && !matches!(planned.op, FileOp::Dir { .. } | FileOp::WholeFile { .. }) {
                    break;
                }
                let copy = leaf && matches!(planned.op, FileOp::Dir { .. });
                if !copy
                    && !ancestor
                        .file_name()
                        .is_some_and(|name| link_names.contains(name))
                {
                    continue;
                }
                let physical = resolver.resolve(ancestor)?;
                let authors = links.get(&physical);
                if authors.is_some()
                    || (copy && target_view.is_link(&physical)? && !owned_link(&physical)?)
                {
                    let group = incompatible.entry(physical).or_default();
                    group.extend(authors.into_iter().flatten().cloned());
                    group.insert(tp.target_id.clone());
                    break;
                }
            }
        }
    }
    for (path, targets) in incompatible {
        conflicts.push(PlanConflict::InstallMode {
            path,
            targets: targets.into_iter().collect(),
            detail: "a symlink and a copy cannot share the same install path".into(),
        });
    }
    if !conflicts.is_empty() {
        return Ok(MergeOutcome {
            merged: None,
            conflicts,
        });
    }

    // 3. Only expand verified copies once the installation modes agree. Keep every child
    //    relative to the resolved root, never canonicalize a path inside the package.
    let mut resolved_ops: Vec<ResolvedOp> = Vec::new();
    for tp in targets {
        for planned in &tp.plan.ops {
            let physical = resolver.resolve(planned.op.path())?;
            if let FileOp::Dir { path } = &planned.op {
                if let Some(copy_skill) = find_copy_skill(&planned.sources, &tp.skills) {
                    let expanded = expand_copy_skill(
                        path,
                        copy_skill,
                        &planned.sources,
                        &tp.write_scope,
                        skill_sources,
                        &mut effects,
                    )?;
                    let replaces_link = target_view.is_link(&physical)? && owned_link(&physical)?;
                    for exp in expanded {
                        let rel = exp.op.path().strip_prefix(path).map_err(|_| {
                            Code::OutOfScope.err("copy is outside the install path")
                        })?;
                        let dest = if rel.as_os_str().is_empty() {
                            physical.clone()
                        } else {
                            physical.join(rel)
                        };
                        if !replaces_link
                            && matches!(exp.op, FileOp::Dir { .. })
                            && target_view.is_link(&dest)?
                        {
                            return Ok(MergeOutcome {
                                merged: None,
                                conflicts: vec![PlanConflict::InstallMode {
                                    path: dest,
                                    targets: vec![tp.target_id.clone()],
                                    detail: "a copy cannot be installed through a symlink".into(),
                                }],
                            });
                        }
                        resolved_ops.push(ResolvedOp {
                            target_id: tp.target_id.clone(),
                            op: with_path(exp.op, dest.clone()),
                            physical_path: dest,
                            sources: exp.sources,
                        });
                    }
                    continue;
                }
            }

            let rewritten = with_path(planned.op.clone(), physical.clone());
            resolved_ops.push(ResolvedOp {
                target_id: tp.target_id.clone(),
                physical_path: physical,
                op: rewritten,
                sources: planned.sources.clone(),
            });
        }
    }

    // 4. Group ops by physical path in deterministic order.
    let mut path_order: Vec<PathBuf> = Vec::new();
    let mut by_path: BTreeMap<PathBuf, Vec<ResolvedOp>> = BTreeMap::new();
    for rop in resolved_ops {
        if !by_path.contains_key(&rop.physical_path) {
            path_order.push(rop.physical_path.clone());
        }
        by_path
            .entry(rop.physical_path.clone())
            .or_default()
            .push(rop);
    }

    // 5. Build reader map: physical path -> all active targets and external known readers.
    let mut target_read_roots: Vec<(String, Vec<PathBuf>)> = Vec::new();
    for tp in targets {
        let mut dirs = Vec::new();
        for p in &tp.read_paths {
            if let Ok(resolved) = resolver.resolve_dir(p) {
                dirs.push(resolved);
            }
        }
        target_read_roots.push((tp.target_id.clone(), dirs));
    }
    let mut external_read_roots: Vec<(String, Vec<PathBuf>)> = Vec::new();
    for kr in known_readers {
        let mut dirs = Vec::new();
        for p in &kr.paths {
            if let Ok(resolved) = resolver.resolve_dir(p) {
                dirs.push(resolved);
            }
        }
        external_read_roots.push((kr.reader.clone(), dirs));
    }

    let mut changeset = Changeset::default();
    let mut readers_report: BTreeMap<PathBuf, Vec<String>> = BTreeMap::new();
    let mut merged_ops_for_check: Vec<PlanOp> = Vec::new();

    for path in path_order {
        let group = by_path.remove(&path).unwrap_or_default();
        let (removes, active): (Vec<ResolvedOp>, Vec<ResolvedOp>) = group
            .into_iter()
            .partition(|r| matches!(r.op, FileOp::Remove { .. }));

        // If every target wants to remove this path, verify Continuo owns it.
        if active.is_empty() {
            if !owned.contains_key(&path) {
                let tgts: Vec<String> = removes
                    .iter()
                    .map(|r| r.target_id.clone())
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .collect();
                conflicts.push(PlanConflict::UnownedRemoval {
                    path: path.clone(),
                    targets: tgts,
                    detail: "cannot remove a path Continuo does not own".into(),
                });
                continue;
            }
            let op = FileOp::Remove { path: path.clone() };
            let before = target_view.current(&op)?;
            let readers: Vec<String> = removes
                .iter()
                .map(|r| r.target_id.clone())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
            let after = target_view.apply(&op, before.as_ref())?;
            merged_ops_for_check.push(PlanOp::from(op));
            changeset.changes.push(FileChange {
                path: path.clone(),
                before,
                after,
                fragments: vec![Fragment {
                    locator: None,
                    sources: Vec::new(),
                    readers,
                    sha256: None,
                    mode: None,
                }],
            });
            continue;
        }

        // Active ops exist (any Remove from another target is dropped under the last-reader rule).
        let has_whole = active.iter().any(|r| r.op.locator().is_none());
        let has_fragment = active.iter().any(|r| r.op.locator().is_some());
        if has_whole && has_fragment {
            let tgts: Vec<String> = active
                .iter()
                .map(|r| r.target_id.clone())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
            conflicts.push(PlanConflict::NodeKind {
                path: path.clone(),
                targets: tgts,
                detail: "a whole-node operation and a fragment operation target the same path"
                    .into(),
            });
            continue;
        }

        // Compute every known reader of this physical path.
        let mut all_readers_of_path: BTreeSet<String> = BTreeSet::new();
        for rop in &active {
            all_readers_of_path.insert(rop.target_id.clone());
        }
        for (tid, roots) in &target_read_roots {
            if roots.iter().any(|r| path == *r || path.starts_with(r)) {
                all_readers_of_path.insert(tid.clone());
            }
        }
        for (reader, roots) in &external_read_roots {
            if roots.iter().any(|r| path == *r || path.starts_with(r)) {
                all_readers_of_path.insert(reader.clone());
            }
        }
        readers_report.insert(path.clone(), all_readers_of_path.iter().cloned().collect());

        if has_whole {
            let first = &active[0];
            let mut incompatible = false;
            let mut install_conflict = false;
            let mut all_targets: BTreeSet<String> = BTreeSet::new();
            let mut merged_sources: Vec<FragmentSource> = Vec::new();
            for rop in &active {
                all_targets.insert(rop.target_id.clone());
                for src in &rop.sources {
                    if !merged_sources.contains(src) {
                        merged_sources.push(src.clone());
                    }
                }
                if rop.op != first.op {
                    incompatible = true;
                    if is_install_mode_mismatch(&first.op, &rop.op) {
                        install_conflict = true;
                    }
                }
            }
            if incompatible {
                let tgts: Vec<String> = all_targets.into_iter().collect();
                if install_conflict {
                    conflicts.push(PlanConflict::InstallMode {
                        path: path.clone(),
                        targets: tgts,
                        detail: "targets disagree on symlink vs copy install mode for this shared resource".into(),
                    });
                } else {
                    conflicts.push(PlanConflict::Content {
                        path: path.clone(),
                        locator: None,
                        targets: tgts,
                        detail: "targets produce different content for the same physical path"
                            .into(),
                    });
                }
                continue;
            }

            check_visibility_expansion(
                &path,
                &merged_sources,
                &all_targets,
                &all_readers_of_path,
                &mut effects,
            );

            // Nothing is installed below a link a copy replaces, and the link is not followed.
            let before = match changeset.below_link(&path) {
                true => None,
                false => target_view.current(&first.op)?,
            };
            let after = target_view.apply(&first.op, before.as_ref())?;
            let sha = transforms::fragment_sha256(&first.op, after.as_ref())?;
            merged_ops_for_check.push(PlanOp::new(first.op.clone(), merged_sources.clone()));
            changeset.changes.push(FileChange {
                path: path.clone(),
                before,
                after,
                fragments: vec![Fragment {
                    locator: None,
                    sources: merged_sources,
                    readers: all_targets.into_iter().collect(),
                    sha256: sha,
                    mode: None,
                }],
            });
        } else {
            // Fragment ops: group by locator, merge identical ones, fold distinct ones.
            let mut loc_order: Vec<String> = Vec::new();
            let mut by_loc: BTreeMap<String, Vec<ResolvedOp>> = BTreeMap::new();
            for rop in active {
                let loc = rop.op.locator().expect("fragment op has locator");
                if !by_loc.contains_key(&loc) {
                    loc_order.push(loc.clone());
                }
                by_loc.entry(loc).or_default().push(rop);
            }

            let mut folded_ops: Vec<(FileOp, Vec<FragmentSource>, BTreeSet<String>)> = Vec::new();
            let mut path_conflict = false;
            for loc in loc_order {
                let list = by_loc.remove(&loc).unwrap_or_default();
                let first = &list[0];
                let mut authors: BTreeSet<String> = BTreeSet::new();
                let mut sources: Vec<FragmentSource> = Vec::new();
                let mut mismatch = false;
                for rop in &list {
                    authors.insert(rop.target_id.clone());
                    for src in &rop.sources {
                        if !sources.contains(src) {
                            sources.push(src.clone());
                        }
                    }
                    if rop.op != first.op {
                        mismatch = true;
                    }
                }
                if mismatch {
                    conflicts.push(PlanConflict::Content {
                        path: path.clone(),
                        locator: Some(loc),
                        targets: authors.into_iter().collect(),
                        detail: "targets produce different content for the same managed region"
                            .into(),
                    });
                    path_conflict = true;
                    continue;
                }
                check_visibility_expansion(
                    &path,
                    &sources,
                    &authors,
                    &all_readers_of_path,
                    &mut effects,
                );
                folded_ops.push((first.op.clone(), sources, authors));
            }
            if path_conflict {
                continue;
            }

            let before = target_view.current(&folded_ops[0].0)?;
            // An empty resident set is a removal intent. If the file never existed,
            // don't create a block or a phantom ownership receipt. An owned missing
            // block must still go through hand-edit detection.
            if before.is_none()
                && !owned.contains_key(&path)
                && folded_ops
                    .iter()
                    .all(|(op, _, _)| matches!(op, FileOp::MarkedBlock { body: None, .. }))
            {
                continue;
            }
            let mut after = before.clone();
            for (op, _, _) in &folded_ops {
                after = target_view.apply(op, after.as_ref())?;
            }
            let mut fragments = Vec::with_capacity(folded_ops.len());
            for (op, sources, authors) in folded_ops {
                let sha = transforms::fragment_sha256(&op, after.as_ref())?;
                merged_ops_for_check.push(PlanOp::new(op.clone(), sources.clone()));
                fragments.push(Fragment {
                    locator: op.locator(),
                    sources,
                    readers: authors.into_iter().collect(),
                    sha256: sha,
                    mode: None,
                });
            }
            changeset.changes.push(FileChange {
                path: path.clone(),
                before,
                after,
                fragments,
            });
        }
    }

    if !conflicts.is_empty() {
        return Ok(MergeOutcome {
            merged: None,
            conflicts,
        });
    }

    for path in transforms::swap::complete(&mut changeset, &target_view, owned)? {
        let targets = changeset
            .changes
            .iter()
            .filter(|c| path.starts_with(&c.path))
            .flat_map(|c| c.fragments.iter().flat_map(|f| f.readers.iter().cloned()))
            .collect::<BTreeSet<_>>();
        conflicts.push(PlanConflict::UnownedRemoval {
            path,
            targets: targets.into_iter().collect(),
            detail: "the directory a link would replace holds this, which Continuo did not write \
                     or which changed since"
                .into(),
        });
    }
    if !conflicts.is_empty() {
        return Ok(MergeOutcome {
            merged: None,
            conflicts,
        });
    }

    // Enforce hand-edit protection across every merged managed region.
    let synthetic_plan = Plan {
        target: "merged".into(),
        agent: "planner".into(),
        ops: merged_ops_for_check,
        effects: Effects::none(),
        degradations: Vec::new(),
        budget: Default::default(),
        manual_steps: Vec::new(),
    };
    transforms::check_owned(&synthetic_plan, &changeset, owned)?;

    // Combine derived diff effects and fragment deletion effects.
    effects.extend(transforms::derive_effects(&changeset, owned));
    effects.extend(transforms::fragment_effects(&changeset, owned));
    dedup_effects(&mut effects);

    Ok(MergeOutcome {
        merged: Some(MergedPlan {
            changeset,
            effects,
            degradations: all_degradations,
            manual_steps: all_manual_steps,
            known_readers: readers_report,
        }),
        conflicts: Vec::new(),
    })
}

fn check_op_path(path: &Path, write_scope: &[PathScope]) -> Result<()> {
    if path.to_str().is_none() {
        return Err(Code::OutOfScope.err("native paths must be UTF-8"));
    }
    if !view::allowed(write_scope, path) {
        return Err(Code::OutOfScope.err("the plan writes outside the adapter's write scope"));
    }
    Ok(())
}

fn with_path(op: FileOp, path: PathBuf) -> FileOp {
    match op {
        FileOp::WholeFile {
            content,
            executable,
            private,
            ..
        } => FileOp::WholeFile {
            path,
            content,
            executable,
            private,
        },
        FileOp::Dir { .. } => FileOp::Dir { path },
        FileOp::Symlink { target, .. } => FileOp::Symlink { path, target },
        FileOp::MarkedBlock {
            start, end, body, ..
        } => FileOp::MarkedBlock {
            path,
            start,
            end,
            body,
        },
        FileOp::StructKey {
            format,
            pointer,
            value,
            ..
        } => FileOp::StructKey {
            path,
            format,
            pointer,
            value,
        },
        FileOp::PluginBundle { files, .. } => FileOp::PluginBundle { path, files },
        FileOp::Remove { .. } => FileOp::Remove { path },
    }
}

pub(in crate::v2) fn is_install_mode_mismatch(a: &FileOp, b: &FileOp) -> bool {
    matches!(
        (a, b),
        (
            FileOp::Symlink { .. },
            FileOp::Dir { .. } | FileOp::WholeFile { .. }
        ) | (
            FileOp::Dir { .. } | FileOp::WholeFile { .. },
            FileOp::Symlink { .. }
        )
    )
}

fn check_visibility_expansion(
    path: &Path,
    sources: &[FragmentSource],
    authors: &BTreeSet<String>,
    all_readers: &BTreeSet<String>,
    effects: &mut Effects,
) {
    let extra_readers: Vec<String> = all_readers
        .iter()
        .filter(|r| !authors.contains(*r))
        .cloned()
        .collect();
    if extra_readers.is_empty() {
        return;
    }
    for src in sources {
        if src.layer != Layer::Common {
            effects.0.push(Effect {
                kind: EffectKind::VisibilityExpansion,
                path: Some(path.display().to_string()),
                entry: Some(src.id.clone()),
                detail: format!(
                    "「{}」写在共用的位置，这些落点也会读到：{}",
                    src.id,
                    extra_readers.join("、")
                ),
            });
        }
    }
}

fn find_copy_skill<'a>(
    sources: &[FragmentSource],
    skills: &'a [ResolvedSkill],
) -> Option<&'a ResolvedSkill> {
    let skill_src = sources.iter().find(|s| s.kind == EntryKind::Skill)?;
    skills
        .iter()
        .find(|s| s.id == skill_src.id && s.install == SkillInstall::Copy)
}

/// Replace the directory each copy-installed skill of one target renders to by the directory
/// and its approved files, for a caller that plans a single target without [`inspect`].
pub fn expand_copies(
    plan: &mut Plan,
    skills: &[ResolvedSkill],
    write_scope: &[PathScope],
    skill_sources: Option<&dyn ReadOnlyView>,
) -> Result<()> {
    let mut ops = Vec::with_capacity(plan.ops.len());
    for planned in std::mem::take(&mut plan.ops) {
        let copy = match &planned.op {
            FileOp::Dir { path } => {
                find_copy_skill(&planned.sources, skills).map(|skill| (path, skill))
            }
            _ => None,
        };
        match copy {
            Some((path, skill)) => ops.extend(expand_copy_skill(
                path,
                skill,
                &planned.sources,
                write_scope,
                skill_sources,
                &mut plan.effects,
            )?),
            None => ops.push(planned),
        }
    }
    plan.ops = ops;
    Ok(())
}

fn expand_copy_skill(
    dest_root: &Path,
    skill: &ResolvedSkill,
    sources: &[FragmentSource],
    write_scope: &[PathScope],
    skill_sources: Option<&dyn ReadOnlyView>,
    effects: &mut Effects,
) -> Result<Vec<PlanOp>> {
    let mut ops = Vec::new();
    ops.push(PlanOp::new(
        FileOp::Dir {
            path: dest_root.to_path_buf(),
        },
        sources.to_vec(),
    ));
    if skill.files.is_empty() {
        return Ok(ops);
    }
    let src_view = skill_sources.ok_or_else(|| {
        Code::Blocked.err("copy-mode skill requires a verified source view to expand files")
    })?;
    let mut seen_dirs: BTreeSet<PathBuf> = BTreeSet::new();
    seen_dirs.insert(dest_root.to_path_buf());

    for file in &skill.files {
        if file.path.is_empty()
            || file.path.starts_with('/')
            || file.path.contains('\\')
            || file
                .path
                .split('/')
                .any(|s| s.is_empty() || s == "." || s == "..")
        {
            return Err(Code::OutOfScope.err("skill file path is not a valid relative path"));
        }
        let src_path = file
            .path
            .split('/')
            .fold(skill.source.clone(), |p, seg| p.join(seg));
        let dest_path = file
            .path
            .split('/')
            .fold(dest_root.to_path_buf(), |p, seg| p.join(seg));
        check_op_path(&dest_path, write_scope)?;

        // Ensure parent directories inside the skill package are created.
        let mut cur = dest_root.to_path_buf();
        let parts: Vec<&str> = file.path.split('/').collect();
        for dir_seg in &parts[..parts.len() - 1] {
            cur.push(dir_seg);
            if seen_dirs.insert(cur.clone()) {
                ops.push(PlanOp::new(
                    FileOp::Dir { path: cur.clone() },
                    sources.to_vec(),
                ));
            }
        }

        let bytes = src_view
            .read(&src_path)?
            .ok_or_else(|| Code::ExternalChange.err("approved skill source file is missing"))?;
        if bytes.len() as u64 != file.len || sha256_hex(&bytes) != file.sha256 {
            return Err(Code::ExternalChange
                .err("approved skill source bytes do not match the recorded digest"));
        }

        if file.path == "SKILL.md" {
            if let Ok(md) = std::str::from_utf8(&bytes) {
                if let Some(detail) = check_skill_frontmatter_extra(md) {
                    effects.0.push(Effect {
                        kind: EffectKind::ToolPermission,
                        path: Some(dest_path.display().to_string()),
                        entry: Some(skill.id.clone()),
                        detail,
                    });
                }
            }
        }

        ops.push(PlanOp::new(
            FileOp::WholeFile {
                path: dest_path,
                content: bytes,
                executable: file.executable,
                private: false,
            },
            sources.to_vec(),
        ));
    }
    Ok(ops)
}

fn check_skill_frontmatter_extra(markdown: &str) -> Option<String> {
    let mut lines = markdown.lines();
    if lines.next()?.trim() != "---" {
        return None;
    }
    let mut yaml = String::new();
    let mut closed = false;
    for line in lines {
        if line.trim() == "---" {
            closed = true;
            break;
        }
        yaml.push_str(line);
        yaml.push('\n');
    }
    if !closed || yaml.trim().is_empty() {
        return None;
    }
    let val = serde_yaml::from_str::<serde_json::Value>(&yaml).ok()?;
    let map = val.as_object()?;
    let extra: Vec<&str> = map
        .keys()
        .map(String::as_str)
        .filter(|k| *k != "name" && *k != "description")
        .collect();
    (!extra.is_empty()).then(|| {
        format!(
            "SKILL.md declares frontmatter keys beyond name/description: {}",
            extra.join(", ")
        )
    })
}

fn dedup_effects(effects: &mut Effects) {
    let mut seen: Vec<Effect> = Vec::with_capacity(effects.0.len());
    for e in effects.0.drain(..) {
        if !seen.contains(&e) {
            seen.push(e);
        }
    }
    effects.0 = seen;
}

#[cfg(all(test, unix))]
mod tests;

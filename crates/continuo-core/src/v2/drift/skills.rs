//! Never use a native link as a read capability. Check only the independently
//! reviewed source root, rejecting new links, files, missing files and mode changes.
use super::*;
use crate::v2::{effects::skill_effects, secrets::sealed};

fn source(skill: &ResolvedSkill, guard: &PathGuard) -> Result<ScopedView> {
    guard.verify(&skill.source)?;
    ScopedView::new(&[PathScope::new(&skill.source).tree("")])
}

fn checked_file(view: &ScopedView, skill: &ResolvedSkill, file: &SkillFile) -> Result<Vec<u8>> {
    let path = skill.source.join(&file.path);
    let stat = view.stat(&path)?.ok_or_else(stale)?;
    if stat.kind != NodeKind::File || stat.executable != file.executable || stat.len != file.len {
        return Err(stale());
    }
    let bytes = view.read(&path)?.ok_or_else(stale)?;
    if sha256_hex(&bytes) != file.sha256 {
        return Err(stale());
    }
    Ok(bytes)
}

fn verify_tree(skill: &ResolvedSkill, guard: &PathGuard) -> Result<()> {
    let view = source(skill, guard)?;
    let mut files: BTreeMap<_, _> = skill
        .files
        .iter()
        .map(|f| (skill.source.join(&f.path), f))
        .collect();
    if files.is_empty() {
        return Err(stale());
    }
    let mut dirs = vec![skill.source.clone()];
    while let Some(dir) = dirs.pop() {
        for name in view.list(&dir)? {
            let path = dir.join(name);
            match view.stat(&path)?.ok_or_else(stale)?.kind {
                NodeKind::Dir => dirs.push(path),
                NodeKind::File => {
                    let file = files.remove(&path).ok_or_else(stale)?;
                    checked_file(&view, skill, file)?;
                }
                NodeKind::Symlink => return Err(stale()),
            }
        }
    }
    if files.is_empty() {
        Ok(())
    } else {
        Err(stale())
    }
}

pub(super) fn pending(op: &PlanOp, target: &ResolvedTarget, guard: &PathGuard) -> bool {
    let FileOp::Symlink { target: source, .. } = &op.op else {
        return false;
    };
    !target.skills.iter().any(|skill| {
        skill.source == *source
            && skill.install == SkillInstall::Symlink
            && op
                .sources
                .iter()
                .any(|s| s.kind == EntryKind::Skill && s.id == skill.id)
            && verify_tree(skill, guard).is_ok()
    })
}

/// Copy installs are directory intents in render, but the B3 planner writes
/// ownership on each file. Reconstitute only this fragment from verified bytes.
pub(super) fn operation(
    plan: &Plan,
    target: &ResolvedTarget,
    region: &Region,
    guard: &PathGuard,
) -> Result<Option<PlanOp>> {
    for op in &plan.ops {
        if op.op.path() == region.path && op.op.locator() == region.locator {
            return Ok(Some(op.clone()));
        }
        let FileOp::Dir { path } = &op.op else {
            continue;
        };
        let Ok(rel) = region.path.strip_prefix(path) else {
            continue;
        };
        let Some(skill) = target.skills.iter().find(|skill| {
            skill.install == SkillInstall::Copy
                && op
                    .sources
                    .iter()
                    .any(|s| s.kind == EntryKind::Skill && s.id == skill.id)
        }) else {
            continue;
        };
        if let Some(file) = skill
            .files
            .iter()
            .find(|f| rel == std::path::Path::new(&f.path))
        {
            guard.verify(&skill.source.join(&file.path))?;
            let content = checked_file(&source(skill, guard)?, skill, file)?;
            return Ok(Some(PlanOp::new(
                FileOp::WholeFile {
                    path: region.path.clone(),
                    content,
                    executable: file.executable,
                    private: false,
                },
                op.sources.clone(),
            )));
        }
        if skill
            .files
            .iter()
            .any(|f| std::path::Path::new(&f.path).starts_with(rel))
        {
            return Ok(Some(PlanOp::new(
                FileOp::Dir {
                    path: region.path.clone(),
                },
                op.sources.clone(),
            )));
        }
    }
    Ok(None)
}

/// What a text file of a copied package does where it is written back. The adapter reports the
/// scripts of a package, and never reads its files.
pub(super) fn written(rendered: &[PlanOp], op: &PlanOp) -> Result<Effects> {
    let FileOp::WholeFile {
        path,
        content,
        executable: false,
        ..
    } = &op.op
    else {
        return Ok(Effects::none());
    };
    let package = rendered.iter().find_map(|p| match &p.op {
        FileOp::Dir { path: dir } if p.sources == op.sources => path.strip_prefix(dir).ok(),
        _ => None,
    });
    let (Some(rel), [source]) = (package.and_then(Path::to_str), op.sources.as_slice()) else {
        return Ok(Effects::none());
    };
    let file = SkillFile {
        path: rel.to_owned(),
        sha256: sha256_hex(content),
        executable: false,
        len: content.len() as u64,
    };
    let read = &mut |_, _: &str| Ok(Some(content.clone()));
    let mut effects = skill_effects(&source.id, None, Some(&[file]), read)?;
    for e in &mut effects.0 {
        e.path = Some(path.display().to_string());
    }
    Ok(effects)
}

/// Copy sources are one-to-one only for our own package files. A vendor file
/// would require updating its lock and verifying the entire snapshot.
pub(super) fn copy_change(
    plan: &Plan,
    fragment: &Fragment,
    target: &ResolvedTarget,
    change: &FileChange,
) -> Option<RepoFileChange> {
    let ([old], [next]) = (
        fragment.sources.as_slice(),
        change.fragments[0].sources.as_slice(),
    ) else {
        return None;
    };
    if old.kind != EntryKind::Skill || next.kind != old.kind || next.id != old.id || !is_id(&old.id)
    {
        return None;
    }
    let skill = target
        .skills
        .iter()
        .find(|s| s.id == next.id && s.install == SkillInstall::Copy)?;
    if !std::path::Path::new(&skill.root).starts_with(format!("skills/{}", skill.id)) {
        return None;
    }
    let dir = plan
        .ops
        .iter()
        .find(|p| matches!(p.op, FileOp::Dir { .. }) && p.sources == change.fragments[0].sources)?;
    let relative = change.path.strip_prefix(dir.op.path()).ok()?.to_str()?;
    let file = skill.files.iter().find(|f| f.path == relative)?;
    let Some(NodeState::File { content, mode }) = &change.before else {
        return None;
    };
    let text = std::str::from_utf8(content).ok()?;
    if text.trim().is_empty() || redact::suspect(content).is_some() {
        return None;
    }
    let executable = mode & 0o111 != 0;
    let before = RepoEntry {
        sha256: file.sha256.clone(),
        executable: file.executable,
    };
    let after = RepoBlob {
        content: content.clone(),
        executable,
    };
    if after.entry() == before {
        return None;
    }
    Some(RepoFileChange {
        path: format!("{}/{relative}", skill.root),
        before: Some(before),
        after: Some(after),
    })
}

impl Drift<'_> {
    pub(super) fn reclaim_copy(
        &self,
        file: RepoFileChange,
        effects: &mut Effects,
    ) -> Result<RepoChangeset> {
        let parent = self.staging.head()?.ok_or_else(stale)?;
        sealed::refuse_reclaim(self.staging, &parent, &file.path)?;
        let existing = self.staging.show(&parent, &file.path)?.ok_or_else(stale)?;
        let entry = file.before.as_ref().ok_or_else(stale)?;
        let after = file.after.as_ref().ok_or_else(stale)?;
        if sha256_hex(&existing) != entry.sha256 {
            return Err(stale());
        }
        let text = std::str::from_utf8(&after.content).map_err(|_| stale())?;
        self.check_portable(text)?;
        let path = Some(file.path.clone());
        if after.executable != entry.executable {
            effects.push(
                EffectKind::ExecutableBit,
                path.clone(),
                "改了技能文件的可执行标记",
            );
        }
        if after.executable || !file.path.ends_with(".md") {
            effects.push(
                EffectKind::ExecutableContent,
                path.clone(),
                "改了技能里的脚本或资源",
            );
        }
        if file.path.ends_with("/SKILL.md") {
            let header = |s: &str| {
                s.split_once("\n---\n")
                    .map(|(h, _)| sha256_hex(h.as_bytes()))
            };
            if header(text) != header(std::str::from_utf8(&existing).map_err(|_| stale())?) {
                effects.push(
                    EffectKind::ToolPermission,
                    path.clone(),
                    "改了技能开头的设置",
                );
            }
        }
        if text.contains("!`") {
            effects.push(
                EffectKind::DynamicCommand,
                path.clone(),
                "技能里有会运行的命令",
            );
        }
        if text.contains('@') {
            effects.push(
                EffectKind::ExternalReference,
                path,
                "技能里可能引用了外部文件",
            );
        }
        Ok(RepoChangeset {
            parent: Some(parent),
            message: "reclaim: edited skill copy".into(),
            changes: vec![file],
        })
    }
}

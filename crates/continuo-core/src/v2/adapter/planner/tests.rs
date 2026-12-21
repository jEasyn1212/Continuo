use super::*;
use crate::v2::{
    adapter::host::HostView,
    contract::{MemoryView, SkillFile},
};
use std::os::unix::fs::symlink;

fn target(root: &Path, id: &str, install: SkillInstall) -> TargetPlan {
    let path = root.join("skills/folio");
    let source = root.join("outside");
    let op = match install {
        SkillInstall::Symlink => FileOp::Symlink {
            path,
            target: source.clone(),
        },
        SkillInstall::Copy => FileOp::Dir { path },
    };
    let src = FragmentSource {
        kind: EntryKind::Skill,
        id: "folio".into(),
        layer: Layer::Common,
        sha256: sha256_hex(b"demo"),
    };
    TargetPlan {
        target_id: id.into(),
        plan: Plan {
            target: id.into(),
            agent: "test".into(),
            ops: vec![PlanOp::new(op, vec![src.clone()])],
            effects: Effects::none(),
            degradations: vec![],
            manual_steps: vec![],
            budget: Default::default(),
        },
        write_scope: vec![PathScope::new(root).tree("skills")],
        read_paths: vec![root.join("skills")],
        skills: vec![ResolvedSkill {
            id: src.id,
            layer: src.layer,
            root: "skills/folio".into(),
            install,
            sha256: src.sha256.clone(),
            source,
            files: vec![SkillFile {
                path: "SKILL.md".into(),
                sha256: src.sha256,
                len: 4,
                executable: false,
            }],
        }],
    }
}

#[test]
fn installed_link_conflicts_before_source_read_or_descendant_resolution() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().canonicalize().unwrap();
    let work = home.join("work");
    let personal = home.join("personal");
    fs::create_dir_all(work.join("skills")).unwrap();
    fs::create_dir_all(&personal).unwrap();
    fs::create_dir_all(work.join("outside")).unwrap();
    let link = work.join("skills/folio");
    symlink(work.join("outside"), &link).unwrap();
    symlink(work.join("skills"), personal.join("skills")).unwrap();
    let a = target(&work, "work", SkillInstall::Symlink);
    let b = target(&personal, "personal", SkillInstall::Copy);
    let view = HostView::open(&a.write_scope, &[]).unwrap();
    let paths = PhysicalPaths::from_fs();
    for pair in [[a.clone(), b.clone()], [b.clone(), a]] {
        let result = inspect(&pair, &[], &paths, &view, None, &Ownership::new()).unwrap();
        assert!(result.merged.is_none());
        assert!(
            matches!(result.conflicts.as_slice(), [PlanConflict::InstallMode{path,targets,..}]
            if path == &link && targets == &["personal","work"])
        );
        let source = MemoryView::new().file(personal.join("outside/SKILL.md"), b"demo".to_vec());
        let error = plan(&pair, &[], &paths, &view, Some(&source), &Ownership::new()).unwrap_err();
        assert_eq!(error.code, "blocked");
        assert!(!format!("{error:?}").contains("outside"));
    }
}

#[test]
fn copy_alone_cannot_descend_through_an_existing_skill_link() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let copy = target(root, "copy", SkillInstall::Copy);
    let link = root.join("skills/folio");
    let view = MemoryView::new().symlink(&link, root.join("missing"));
    let result = inspect(
        &[copy],
        &[],
        &PhysicalPaths::default(),
        &view,
        None,
        &Ownership::new(),
    )
    .unwrap();
    assert!(
        matches!(result.conflicts.as_slice(), [PlanConflict::InstallMode{path,..}] if path == &link)
    );
}

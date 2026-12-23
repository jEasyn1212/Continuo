//! A skill that was installed as a link is later installed as a copy, and the other way round:
//! through a decision, its undo, an automatic round, and stopped at every step.
use super::*;
use continuo_core::v2::effective::status::Status;
use std::{
    cell::Cell,
    os::unix::fs::{symlink, PermissionsExt},
};

const INSTALL: &str = "notes/paper-install.md";

type Nodes = BTreeMap<PathBuf, (u32, Vec<u8>)>;

/// Every node below `root` with its permissions and bytes or link target.
fn nodes(root: &Path) -> Nodes {
    let mut out = Nodes::new();
    for entry in fs::read_dir(root).unwrap() {
        let path = entry.unwrap().path();
        let meta = fs::symlink_metadata(&path).unwrap();
        let mode = meta.permissions().mode() & 0o7777;
        if meta.is_symlink() {
            let to = fs::read_link(&path).unwrap().into_os_string();
            out.insert(path, (0, to.into_encoded_bytes()));
        } else if meta.is_dir() {
            out.extend(nodes(&path));
            out.insert(path, (mode, b"dir".to_vec()));
        } else {
            out.insert(path.clone(), (mode, fs::read(&path).unwrap()));
        }
    }
    out
}

fn paper(d: &Device) -> PathBuf {
    d.claude().join("skills/paper")
}

fn is_link(d: &Device) -> bool {
    fs::symlink_metadata(paper(d)).unwrap().is_symlink()
}

fn nested() -> Device {
    let a = initial();
    a.publish(&[("skills/paper/tools/cut.sh", "#!/bin/sh\necho cut\n", true)]);
    a
}

thread_local!(static STOP: Cell<(&'static str, usize)> = const { Cell::new(("", 0)) });

/// Interrupt the commit of what is held the `hit`-th time a native node reaches `step`.
fn stop(d: &Device, step: &'static str, hit: usize) {
    let mut ctx = Ctx::new(d);
    let (prepared, proof) = {
        let e = ctx.engine();
        let keys: Vec<EntryKey> = e.held().unwrap().into_iter().map(|h| h.key).collect();
        let prepared = e.prepare_decide(&keys).unwrap();
        let caller = Caller::app(Policy::FULL, Box::new(approved(prepared.binding.clone())));
        let proof = e.authorize(&caller, &prepared).unwrap();
        (prepared, proof)
    };
    STOP.set((step, hit));
    ctx.writer = Writer::new(&d.paths).with_fault(|phase, at| {
        let (step, hit) = STOP.get();
        phase == "node" && at == step && hit > 0 && {
            STOP.set((step, hit - 1));
            hit == 1
        }
    });
    let error = ctx.engine().commit(prepared, proof.as_ref()).unwrap_err();
    assert!(Code::Io.is(&error), "{step} #{hit}: {error}");
    assert_eq!(STOP.get().1, 0, "{step} #{hit}");
}

#[test]
fn a_linked_skill_becomes_a_private_copy_and_a_link_again() {
    let a = nested();
    let b = joined(&a);
    assert!(is_link(&b));
    let linked = nodes(&b.claude());

    // 1. The landing now wants a copy. The link stays until this machine decides.
    a.publish(&[(INSTALL, "copy\n", false)]);
    let ctx = Ctx::new(&b);
    let r = ctx.round().unwrap();
    assert!(r.applied.is_empty(), "{r:?}");
    assert_eq!(r.held.len(), 1);
    assert!(r.held[0].reasons.contains(&Reason::Effect {
        kind: EffectKind::LayoutChange
    }));
    assert!(is_link(&b));
    assert_eq!(script_via_link(&b), SCRIPT);
    let e = ctx.engine();
    let prepared = e.prepare_decide(&[key(Slot::Skill, "paper")]).unwrap();
    // Writing its scripts is what it is: executable content, the owner confirms it.
    let kinds: BTreeSet<EffectKind> = prepared.effects.0.iter().map(|e| e.kind).collect();
    assert!(kinds.contains(&EffectKind::ExecutableContent), "{kinds:?}");
    assert!(!kinds.contains(&EffectKind::Unknown), "{kinds:?}");
    assert!(prepared.effects.assurance() == continuo_core::v2::contract::Assurance::Owner);
    drop(prepared);

    let r = ctx.accept(&[key(Slot::Skill, "paper")]);
    let record = r.record.unwrap();
    let copied = nodes(&b.claude());
    let dir = paper(&b);
    assert_eq!(copied[&dir], (0o700, b"dir".to_vec()));
    assert_eq!(copied[&dir.join("tools")], (0o700, b"dir".to_vec()));
    assert_eq!(copied[&dir.join("SKILL.md")].1, SKILL.as_bytes());
    assert_eq!(
        copied[&dir.join("run.sh")],
        (0o755, SCRIPT.as_bytes().to_vec())
    );
    assert_eq!(copied[&dir.join("tools/cut.sh")].0, 0o755);

    // 2. Nothing is left to do, and nothing in the library or the held copies changed hands.
    let receipts = ctx.writer.receipts().unwrap().len();
    ctx.round().unwrap();
    assert_eq!(ctx.writer.receipts().unwrap().len(), receipts);
    assert_eq!(nodes(&b.claude()), copied);

    // 3. Undoing the decision brings the link back, and a link to what was approved.
    let e = ctx.engine();
    let prepared = e.prepare_undo(&record).unwrap();
    let kinds: BTreeSet<EffectKind> = prepared.effects.0.iter().map(|e| e.kind).collect();
    assert!(kinds.contains(&EffectKind::Deletion), "{kinds:?}");
    assert!(kinds.contains(&EffectKind::ExternalReference), "{kinds:?}");
    assert!(!kinds.contains(&EffectKind::Unknown), "{kinds:?}");
    let caller = Caller::app(Policy::FULL, Box::new(approved(prepared.binding.clone())));
    let proof = e.authorize(&caller, &prepared).unwrap();
    e.commit(prepared, proof.as_ref()).unwrap();
    assert_eq!(nodes(&b.claude()), linked);
    ctx.round().unwrap();
    assert!(is_link(&b), "the undone version is not applied again");
    drop(ctx);

    // 4. The library wants a link again after this machine had the copy.
    let c = joined(&a);
    let ctx = Ctx::new(&c);
    assert!(!is_link(&c), "a first landing installs the copy directly");
    let text = SKILL.replace("Fold along", "Always fold along");
    a.publish(&[("skills/paper/SKILL.md", &text, false)]);
    let r = ctx.round().unwrap();
    assert_eq!(r.applied, vec![key(Slot::Skill, "paper")], "{r:?}");
    assert_eq!(
        fs::read_to_string(paper(&c).join("SKILL.md")).unwrap(),
        text,
        "plain text still reaches the copy by itself"
    );
    a.publish(&[(INSTALL, "link\n", false)]);
    ctx.round().unwrap();
    assert!(!is_link(&c));
    ctx.accept_all();
    assert!(is_link(&c));
    assert_eq!(script_via_link(&c), SCRIPT);
    let receipts = ctx.writer.receipts().unwrap().len();
    ctx.round().unwrap();
    assert_eq!(ctx.writer.receipts().unwrap().len(), receipts);
}

/// Every single write step is stopped in `writer_swap`; here, that a round's own journal, the
/// ledger and the worktree agree with what the writer put back or finished.
#[test]
fn a_decision_stopped_in_the_middle_of_a_swap_returns_or_completes() {
    let a = nested();
    let b = joined(&a);
    let ways: [(&str, &[(&str, usize)]); 2] = [
        ("copy\n", &[("tempdir", 1), ("swap", 1), ("temp", 2)]),
        ("link\n", &[("remove", 2), ("swap", 1), ("rename", 1)]),
    ];
    for (way, stops) in ways {
        a.publish(&[(INSTALL, way, false)]);
        Ctx::new(&b).round().unwrap();
        let old = nodes(&b.claude());
        let head = b.worktree();
        for (step, hit) in stops {
            stop(&b, step, *hit);
            let ctx = Ctx::new(&b); // restart
            assert_eq!(
                ctx.engine().recover().unwrap(),
                Some(SwitchOutcome::RolledBack),
                "{way} {step}"
            );
            assert_eq!(nodes(&b.claude()), old, "{way} {step}");
            assert_eq!(b.worktree(), head);
            assert!(ctx.writer.switch_pending().unwrap().is_none());
            assert_eq!(ctx.engine().held().unwrap().len(), 1);
            // Two failures of one plan stop it on purpose; each of these is a new attempt.
            let mut status = Status::load(&b.paths).unwrap();
            status.failure = None;
            status.save(&ctx.lock).unwrap();
        }
        let ctx = Ctx::new(&b);
        ctx.accept_all();
        assert_eq!(is_link(&b), way == "link\n", "{way}");
        let new = nodes(&b.claude());
        assert_ne!(new, old, "{way}");
        ctx.round().unwrap();
        assert_eq!(nodes(&b.claude()), new, "{way}");
    }
}

#[test]
fn a_swap_needs_a_link_or_a_directory_nobody_else_touched() {
    let a = nested();
    let b = joined(&a);
    let elsewhere = b.home.join("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    fs::write(elsewhere.join("SKILL.md"), "Mine.\n").unwrap();
    a.publish(&[(INSTALL, "copy\n", false)]);
    let ctx = Ctx::new(&b);
    ctx.round().unwrap();
    let target = fs::read_link(paper(&b)).unwrap();

    // The link was pointed elsewhere by hand: it is not Continuo's any more.
    fs::remove_file(paper(&b)).unwrap();
    symlink(&elsewhere, paper(&b)).unwrap();
    let error = ctx
        .engine()
        .prepare_decide(&[key(Slot::Skill, "paper")])
        .unwrap_err();
    assert!(Code::ExternalChange.is(&error), "{error}");
    ctx.round().unwrap();
    assert_eq!(fs::read_link(paper(&b)).unwrap(), elsewhere);
    assert_eq!(
        fs::read_to_string(elsewhere.join("SKILL.md")).unwrap(),
        "Mine.\n"
    );
    fs::remove_file(paper(&b)).unwrap();
    symlink(&target, paper(&b)).unwrap();
    ctx.accept(&[key(Slot::Skill, "paper")]);
    assert!(!is_link(&b));

    // A file the person put into the copy, and one they changed, keep the copy where it is.
    a.publish(&[(INSTALL, "link\n", false)]);
    ctx.round().unwrap();
    let dir = paper(&b);
    let mine = dir.join("tools/mine.txt");
    let owned = dir.join("run.sh");
    for (path, text) in [(&mine, "mine"), (&owned, "#!/bin/sh\necho mine\n")] {
        let before = fs::read(path).ok();
        fs::write(path, text).unwrap();
        let old = nodes(&b.claude());
        let error = ctx
            .engine()
            .prepare_decide(&[key(Slot::Skill, "paper")])
            .unwrap_err();
        assert!(Code::Blocked.is(&error) || Code::ExternalChange.is(&error));
        let details = error.details.unwrap_or_default().to_string();
        assert!(
            details.contains(path.to_str().unwrap()) || path == &owned,
            "{details}"
        );
        assert_eq!(nodes(&b.claude()), old);
        match before {
            Some(bytes) => fs::write(path, bytes).unwrap(),
            None => fs::remove_file(path).unwrap(),
        }
    }
    ctx.accept(&[key(Slot::Skill, "paper")]);
    assert!(is_link(&b));
}

/// What Finder left in a copy goes away with it when the skill is linked again; a link of that
/// name is the person's and keeps the copy where it is.
#[test]
fn what_finder_left_in_a_copy_is_in_nobodys_way() {
    let a = nested();
    let b = joined(&a);
    a.publish(&[(INSTALL, "copy\n", false)]);
    let ctx = Ctx::new(&b);
    ctx.round().unwrap();
    ctx.accept(&[key(Slot::Skill, "paper")]);
    assert!(!is_link(&b));
    a.publish(&[(INSTALL, "link\n", false)]);
    ctx.round().unwrap();
    let finder = paper(&b).join("tools/.DS_Store");
    symlink("mine.txt", &finder).unwrap();
    let error = ctx
        .engine()
        .prepare_decide(&[key(Slot::Skill, "paper")])
        .unwrap_err();
    assert!(Code::Blocked.is(&error), "{error}");
    let details = error.details.unwrap_or_default().to_string();
    assert!(details.contains("tools/.DS_Store"), "{details}");
    fs::remove_file(&finder).unwrap();
    for dir in ["", "tools"] {
        fs::write(paper(&b).join(dir).join(".DS_Store"), "Bud1").unwrap();
    }
    ctx.accept(&[key(Slot::Skill, "paper")]);
    assert!(is_link(&b));
}

use super::*;
use crate::v2::{git::control::Git, library::Library};
use std::fs;
use tempfile::TempDir;

const HEADER: &str = "---\ntitle: Desk\n---\n";
const BEFORE: &str = "Keep the originals.";
const EDIT: &str = "Keep every original.";
const NOTE: &str = "notes/desk.md";
const GUIDE: &str = include_str!("../adapter/first_party/hermes/samples/skills/own-guide/SKILL.md");

struct Fixture {
    _temp: TempDir,
    writer: Writer,
    staging: Staging,
    lock: TxLock,
    host: AdapterHost,
    targets: Vec<(Instance, ResolvedTarget)>,
    path: PathBuf,
}

fn note(id: &str, body: &str) -> ResolvedNote {
    ResolvedNote {
        id: id.into(),
        title: "Desk".into(),
        body: body.into(),
        layer: Layer::Persona,
        sha256: sha256_hex(format!("{HEADER}{body}").as_bytes()),
    }
}

impl Fixture {
    fn new(agent: &str) -> Self {
        let tmp = TempDir::new().unwrap();
        let home = tmp.path().canonicalize().unwrap().join("user");
        let root = home.join("desk");
        fs::create_dir_all(&root).unwrap();
        let (version, file, sample) = match agent {
            "claude-code" => (
                "2.0.0",
                "CLAUDE.md",
                include_str!(
                    "../adapter/first_party/claude-code/samples/native.personal.CLAUDE.md"
                ),
            ),
            "codex" => (
                "0.177.4",
                "work.config.toml",
                include_str!("../adapter/first_party/codex/samples/work.config.toml"),
            ),
            "hermes" => (
                "0.22.5",
                "SOUL.md",
                include_str!("../adapter/first_party/hermes/samples/native.plain.SOUL.md"),
            ),
            _ => unreachable!(),
        };
        let path = root.join(file);
        fs::write(&path, sample).unwrap();
        let paths = LocalPaths::for_home(&home);
        let guard = PathGuard::new(home.clone(), LegacyDirs::new(&home, None)).unwrap();
        let lock = TxLock::acquire(&guard, &paths).unwrap();
        let staging = Staging::new(&paths, Git::default());
        staging.init(&lock).unwrap();
        let mut host = AdapterHost::new(&home);
        host.register_verified(include_str!("../adapter/first_party/codex/manifest.toml"))
            .unwrap();
        let profile = (agent == "codex").then(|| "work".into());
        let instance = Instance {
            agent: agent.into(),
            home: root.clone(),
            native_profile: profile.clone(),
            version: Some(version.into()),
            read_only: false,
            skills_home: None,
            skills_with: Vec::new(),
        };
        let target = ResolvedTarget {
            layout: "gallery".into(),
            id: "desk".into(),
            agent: agent.into(),
            home: root,
            native_profile: profile,
            persona: Some("work".into()),
            install: SkillInstall::Symlink,
            always: vec![note("desk", BEFORE)],
            on_demand: vec![],
            manual: vec![],
            skills: vec![],
            mcp: vec![],
            extension: Default::default(),
        };
        Self {
            _temp: tmp,
            writer: Writer::new(&paths),
            staging,
            lock,
            host,
            targets: vec![(instance, target)],
            path,
        }
    }

    fn seed(&self) -> String {
        let mut init =
            Library::init_changeset(&uuid::Uuid::new_v4().to_string(), "common").unwrap();
        for n in &self.targets[0].1.always {
            init.changes.push(RepoFileChange {
                path: format!("notes/{}.md", n.id),
                before: None,
                after: Some(RepoBlob::text(format!("{HEADER}{}", n.body))),
            });
        }
        self.staging.commit(&self.lock, &init).unwrap()
    }

    // Simulate a previously approved takeover. Native writes always use A3.
    fn install(&self) -> Receipt {
        let (inst, t) = &self.targets[0];
        let r = self.host.render(inst, t).unwrap();
        let view = HostView::open(&r.scope.write, &r.scope.fields).unwrap();
        let changes = transforms::changeset(&r.plan, &r.scope.write, view.materializer()).unwrap();
        self.writer.apply(&self.lock, &changes).unwrap().unwrap()
    }

    fn drift(&self) -> Drift<'_> {
        Drift {
            writer: &self.writer,
            host: &self.host,
            lock: &self.lock,
            targets: &self.targets,
            staging: &self.staging,
            records: None,
        }
    }

    fn row(&self) -> Review {
        self.drift()
            .inspect("desk")
            .unwrap()
            .into_iter()
            .find(|r| r.region.path == self.path)
            .unwrap()
    }

    fn native(&self) -> String {
        fs::read_to_string(&self.path).unwrap()
    }

    fn edit(&self, old: &str, new: &str) {
        let raw = self.native();
        assert!(raw.contains(old));
        fs::write(&self.path, raw.replace(old, new)).unwrap();
    }

    fn resolve(&self, row: &Review, action: Action) -> Resolution {
        let preview = self.drift().prepare(row, action).unwrap();
        let proof = approve(&preview);
        self.drift().apply(row, action, &proof, None).unwrap()
    }
}

fn approve(p: &Preview) -> Confirmation {
    let caller = Caller::app(
        Policy::FULL,
        Box::new(approved(p.binding.digest().unwrap())),
    );
    authorize(Confirm::Always, &caller, &p.binding, &p.effects, &p.summary)
        .unwrap()
        .unwrap()
}

fn confirmed_reclaim(mut f: Fixture) {
    f.targets[0]
        .1
        .always
        .push(note("second", "Separate content.\n"));
    let mut other = f.targets[0].clone();
    other.1.id = "gallery".into();
    other.0.home = f.host.user_home().join("other");
    other.1.home.clone_from(&other.0.home);
    other.1.always.pop();
    f.targets.push(other);
    let first = f.seed();
    f.install();
    assert_eq!(f.row().status, Status::Clean);
    f.edit(BEFORE, EDIT);
    let edited = f.native();
    let row = f.row();
    assert_eq!(row.status, Status::Edited);
    assert_eq!(
        row.actions,
        [Action::Reclaim, Action::Restore, Action::Unmanage]
    );
    assert_eq!(row.candidates.len(), 1);
    assert_eq!(row.other_targets, ["gallery"]);
    let p = f.drift().prepare(&row, Action::Reclaim).unwrap();
    for caller in [
        Caller::mcp(Policy::FULL),
        Caller::background(Policy::FULL),
        Caller::cli_batch(Policy::FULL),
    ] {
        let err =
            authorize(Confirm::Always, &caller, &p.binding, &p.effects, &p.summary).unwrap_err();
        assert_eq!(err.code, "needs_local_confirmation");
    }
    assert_eq!(f.staging.head().unwrap(), Some(first.clone()));
    let proof = approve(&p);
    assert!(f
        .drift()
        .apply(&row, Action::Restore, &proof, None)
        .is_err());
    let result = f
        .drift()
        .apply(&row, Action::Reclaim, &proof, None)
        .unwrap();
    let head = result.commit.unwrap();
    assert_eq!(
        f.staging.changed(&first, &head).unwrap(),
        BTreeSet::from([NOTE.into()])
    );
    assert_eq!(
        f.staging.show(&head, NOTE).unwrap().unwrap(),
        format!("{HEADER}{EDIT}").as_bytes()
    );
    assert_eq!(f.native(), edited);
    assert!(result.receipt.is_none());
    assert!(f
        .drift()
        .apply(&row, Action::Reclaim, &proof, None)
        .is_err());
    // Once the reviewed target advances, an identical rendering only updates ownership.
    for (_, t) in &mut f.targets {
        t.always[0] = note("desk", EDIT)
    }
    let same = f.row();
    assert_eq!(same.status, Status::Converged);
    let result = f.resolve(&same, Action::Reclaim);
    assert!(result.commit.is_none());
    assert_eq!(result.receipt.unwrap().writes, 0);
    assert_eq!(f.staging.head().unwrap(), Some(head));
    assert_eq!(f.row().status, Status::Clean);
    assert_eq!(f.native(), edited);
}

fn restore_and_rollback(f: Fixture) {
    f.install();
    let initial = f.native();
    let outside = "# Keep this local comment\n";
    fs::write(&f.path, format!("{outside}{initial}")).unwrap();
    assert_eq!(f.row().status, Status::Clean);
    f.edit(BEFORE, EDIT);
    let row = f.row();
    let approved = approve(&f.drift().prepare(&row, Action::Restore).unwrap());
    f.edit("local comment", "later comment");
    let later = f.native();
    assert!(f
        .drift()
        .apply(&row, Action::Restore, &approved, None)
        .is_err());
    assert_eq!(f.native(), later);
    let r = f.resolve(&f.row(), Action::Restore);
    assert!(r.commit.is_none());
    let receipt = r.receipt.unwrap();
    assert_eq!(receipt.writes, 1);
    assert_eq!(f.native(), later.replace(EDIT, BEFORE));
    assert_eq!(f.row().status, Status::Clean);
    let rollback = f.writer.rollback_plan(&receipt.id).unwrap();
    f.writer.apply(&f.lock, &rollback).unwrap();
    assert_eq!(f.native(), later);
    assert_eq!(f.row().status, Status::Edited);
}

fn unmanage(f: Fixture) {
    f.install();
    f.edit(BEFORE, EDIT);
    let native = f.native();
    let resolution = f.resolve(&f.row(), Action::Unmanage);
    assert_eq!(resolution.receipt.unwrap().writes, 0);
    assert!(resolution.commit.is_none());
    assert!(f.drift().inspect("desk").unwrap().is_empty());
    assert_eq!(f.native(), native);
    let (i, t) = &f.targets[0];
    let r = f.host.render(i, t).unwrap();
    let view = HostView::open(&r.scope.write, &r.scope.fields).unwrap();
    let changes = transforms::changeset(&r.plan, &r.scope.write, view.materializer()).unwrap();
    assert!(transforms::check_owned(&r.plan, &changes, &f.writer.ownership().unwrap()).is_err());
}

fn ambiguity(mut f: Fixture) {
    f.targets[0]
        .1
        .always
        .push(note("other", "Separate text.\n"));
    f.install();
    let written = f.native();
    f.edit("<!-- continuo:note other -->", "boundary gone");
    let row = f.row();
    assert_eq!(row.candidates.len(), 2);
    assert_eq!(row.actions, [Action::Restore, Action::Unmanage]);
    assert!(f.drift().prepare(&row, Action::Reclaim).is_err());
    assert!(f.native().contains("boundary gone"));
    f.resolve(&row, Action::Restore);
    assert_eq!(f.native(), written);
    assert!(f.staging.head().unwrap().is_none());
}

fn deletion(f: Fixture) {
    let head = f.seed();
    f.install();
    fs::remove_file(&f.path).unwrap();
    let row = f.row();
    assert_eq!(row.status, Status::Deleted);
    assert!(row.current.is_none());
    assert!(f.drift().prepare(&row, Action::Reclaim).is_err());
    assert!(!f.path.exists());
    assert_eq!(f.staging.head().unwrap(), Some(head));
    f.resolve(&row, Action::Restore);
    assert_eq!(f.row().status, Status::Clean);
}

fn conflict(mut f: Fixture) {
    f.install();
    f.targets[0].1.always[0] = note("desk", "Incoming.");
    assert_eq!(f.row().status, Status::Update);
    f.edit(BEFORE, EDIT);
    let row = f.row();
    assert_eq!(row.status, Status::Conflict);
    assert_ne!(row.base, row.current);
    assert_ne!(row.base, row.desired);
    assert_ne!(row.current, row.desired);
    let proof = approve(&f.drift().prepare(&row, Action::Restore).unwrap());
    f.edit(EDIT, "Later edit.");
    assert!(f
        .drift()
        .apply(&row, Action::Restore, &proof, None)
        .is_err());
    assert!(f.native().contains("Later edit."));
    f.resolve(&f.row(), Action::Restore);
    assert!(f.native().contains("Incoming."));
    assert_eq!(f.row().status, Status::Clean);
}

fn refuse_unsafe_text(f: Fixture) {
    let first = f.seed();
    f.install();
    let path = f.host.user_home().join("private/notes");
    f.edit(BEFORE, path.to_str().unwrap());
    let row = f.row();
    assert!(f.drift().prepare(&row, Action::Reclaim).is_err());
    let fake = format!("Bearer {}", "w".repeat(48));
    f.edit(path.to_str().unwrap(), &fake);
    let blocked = f.row();
    assert!(!blocked.actions.contains(&Action::Reclaim));
    let err = f.drift().prepare(&blocked, Action::Reclaim).unwrap_err();
    assert!(!format!(
        "{blocked:?} {err:?} {}",
        serde_json::to_string(&blocked).unwrap()
    )
    .contains(&fake));
    assert_eq!(f.staging.head().unwrap(), Some(first));
    assert!(f.native().contains(&fake));
}

fn add_skill(f: &mut Fixture, install: SkillInstall) -> PathBuf {
    let source = f.host.user_home().join("active/skills/own-guide");
    fs::create_dir_all(&source).unwrap();
    fs::write(source.join("SKILL.md"), GUIDE).unwrap();
    f.targets[0].1.skills.push(ResolvedSkill {
        id: "own-guide".into(),
        layer: Layer::Common,
        root: "skills/own-guide".into(),
        install,
        sha256: sha256_hex(GUIDE.as_bytes()),
        source: source.clone(),
        files: vec![SkillFile {
            path: "SKILL.md".into(),
            sha256: sha256_hex(GUIDE.as_bytes()),
            executable: false,
            len: GUIDE.len() as u64,
        }],
    });
    source
}

fn link_review(mut f: Fixture) {
    let source = add_skill(&mut f, SkillInstall::Symlink);
    let (i, t) = &f.targets[0];
    let plan = f.host.render(i, t).unwrap().plan;
    let link = plan
        .ops
        .iter()
        .find(|p| matches!(p.op, FileOp::Symlink { .. }))
        .unwrap()
        .op
        .path();
    fs::create_dir_all(link.parent().unwrap()).unwrap();
    f.install();
    assert_eq!(fs::read_link(link).unwrap(), source);
    let inspect = || {
        f.drift()
            .inspect("desk")
            .unwrap()
            .into_iter()
            .find(|r| r.region.path == link)
            .unwrap()
    };
    assert_eq!(inspect().status, Status::Clean);
    fs::write(source.join("SKILL.md"), "Unreviewed text").unwrap();
    let review = inspect();
    assert_eq!(review.status, Status::PendingReview);
    assert!(review.actions.is_empty());
    assert!(f.drift().prepare(&review, Action::Reclaim).is_err());
    assert_eq!(f.row().status, Status::Clean);
    fs::write(source.join("SKILL.md"), GUIDE).unwrap();
    fs::write(source.join("extra"), "new file").unwrap();
    assert_eq!(inspect().status, Status::PendingReview);
    fs::remove_file(source.join("extra")).unwrap();
    fs::remove_file(link).unwrap();
    std::os::unix::fs::symlink(f.host.user_home().join("unapproved"), link).unwrap();
    assert_eq!(inspect().status, Status::Edited);
    assert!(f.staging.head().unwrap().is_none());
}

macro_rules! family {
    ($name:ident, $agent:literal, $($case:ident),+) => {
        mod $name {
            use super::Fixture;
            $(#[test] fn $case() {super::$case(Fixture::new($agent));})+
        }
    };
}
macro_rules! suite {
    ($name:ident,$agent:literal) => {
        family!(
            $name,
            $agent,
            confirmed_reclaim,
            restore_and_rollback,
            unmanage,
            ambiguity,
            deletion,
            conflict,
            refuse_unsafe_text,
            own_copy,
            shared_readers,
            stale_source,
            same_file_servers,
            generated_skill,
            index_is_not_a_note,
            link_review
        );
    };
}
suite!(claude_code, "claude-code");
suite!(codex, "codex");
suite!(hermes, "hermes");

fn same_file_servers(mut f: Fixture) {
    let t = &mut f.targets[0].1;
    let (file, sample) = match t.agent.as_str() {
        "claude-code" => (
            ".claude.json",
            include_str!("../adapter/first_party/claude-code/samples/native.claude.json"),
        ),
        "codex" => (
            "config.toml",
            include_str!("../adapter/first_party/codex/samples/config.toml"),
        ),
        _ => (
            "config.yaml",
            include_str!("../adapter/first_party/hermes/samples/native.config.yaml"),
        ),
    };
    let path = t.home.join(file);
    fs::write(&path, sample).unwrap();
    let mut init = Library::init_changeset(&uuid::Uuid::new_v4().to_string(), "common").unwrap();
    for id in ["paper", "ink"] {
        let url = format!("https://{id}.invalid/mcp");
        let text = format!("# never replace this comment\ntransport = \"http\"\nurl = \"{url}\"\n");
        let name = format!("mcp/{id}.toml");
        t.mcp.push(ResolvedMcp {
            id: id.into(),
            layer: Layer::Common,
            transport: "http".into(),
            fields: serde_json::json!({"url":url}),
            sha256: connection::digest(&name, text.as_bytes()),
        });
        init.changes.push(RepoFileChange {
            path: name,
            before: None,
            after: Some(RepoBlob::text(text)),
        });
    }
    let base = f.staging.commit(&f.lock, &init).unwrap();
    f.install();
    let installed = fs::read_to_string(&path).unwrap();
    let current = installed
        .replace("https://paper.invalid/mcp", "https://new-paper.invalid/mcp")
        .replace("ink.invalid/mcp", "new-ink.invalid/mcp");
    fs::write(&path, &current).unwrap();
    let row = |name: &str| {
        f.drift()
            .inspect("desk")
            .unwrap()
            .into_iter()
            .find(|r| r.region.path == path && r.region.locator.as_ref().unwrap().ends_with(name))
            .unwrap()
    };
    let paper = row("/paper");
    assert_eq!(paper.status, Status::Edited);
    assert_eq!(row("/ink").status, Status::Edited);
    let p = f.drift().prepare(&paper, Action::Restore).unwrap();
    assert_eq!(p.effects.tier(), Tier::Confirm);
    let output = format!("{p:?} {}", serde_json::to_string(&p).unwrap());
    assert!(!output.contains("fictional-oauth-access"));
    assert!(!output.contains("curator@"));
    assert!(!output.contains("fictional-bearer"));
    f.resolve(&paper, Action::Restore);
    // Keep the entire native document out of failure diagnostics as well.
    assert_eq!(
        sha256_hex(&fs::read(&path).unwrap()),
        sha256_hex(
            installed
                .replace("ink.invalid/mcp", "new-ink.invalid/mcp")
                .as_bytes()
        )
    );
    assert_eq!(row("/paper").status, Status::Clean);
    let ink = row("/ink");
    assert_eq!(ink.status, Status::Edited);
    let p = f.drift().prepare(&ink, Action::Reclaim).unwrap();
    assert_eq!(p.effects.tier(), Tier::Confirm);
    let head = f.resolve(&ink, Action::Reclaim).commit.unwrap();
    assert_eq!(
        f.staging.changed(&base, &head).unwrap(),
        BTreeSet::from(["mcp/ink.toml".into()])
    );
    let file = String::from_utf8(f.staging.show(&head, "mcp/ink.toml").unwrap().unwrap()).unwrap();
    assert!(file.contains("never replace this comment") && file.contains("new-ink.invalid"));
    let receipt = f.resolve(&ink, Action::Unmanage).receipt.unwrap();
    assert_eq!(receipt.writes, 0);
    assert_eq!(row("/paper").status, Status::Clean);
    assert_eq!(f.writer.ownership().unwrap()[&path].len(), 1);
    let (i, t) = &f.targets[0];
    let mut plan = f.host.render(i, t).unwrap().plan;
    f.drift().exclude_unmanaged(&mut plan, &mut []).unwrap();
    assert_eq!(plan.ops.iter().filter(|p| p.op.path() == path).count(), 1);

    // Read once for all landings, the receipts say the same.
    let read = Records::read(&f.writer, &f.lock).unwrap();
    assert_eq!(read.owned, f.writer.ownership().unwrap());
    let once = Drift {
        records: Some(&read),
        ..f.drift()
    };
    let rows = |d: &Drift<'_>| serde_json::to_value(d.inspect("desk").unwrap()).unwrap();
    assert_eq!(rows(&once), rows(&f.drift()));
}

fn on_demand(f: &Fixture, layer: Layer) -> ResolvedOnDemand {
    ResolvedOnDemand {
        id: "desk".into(),
        title: "Desk".into(),
        layer,
        when: "When asked".into(),
        body: BEFORE.into(),
        sha256: note("desk", BEFORE).sha256,
        paths: Vec::new(),
        path: f.host.user_home().join("active/notes/desk.md"),
    }
}

fn generated_skill(mut f: Fixture) {
    f.seed();
    let od = on_demand(&f, Layer::Common);
    let (i, t) = &mut f.targets[0];
    t.always.clear();
    t.on_demand.push(od);
    let plan = f.host.render(i, t).unwrap().plan;
    f.path = plan
        .ops
        .iter()
        .find(|p| p.op.path().ends_with("SKILL.md"))
        .unwrap()
        .op
        .path()
        .to_owned();
    fs::create_dir_all(f.path.parent().unwrap()).unwrap();
    f.install();
    f.edit("When asked", "injected");
    assert!(!f.row().actions.contains(&Action::Reclaim));
    f.edit("injected", "When asked");
    f.edit(BEFORE, EDIT);
    let head = f.resolve(&f.row(), Action::Reclaim).commit.unwrap();
    assert_eq!(
        f.staging.show(&head, NOTE).unwrap().unwrap(),
        format!("{HEADER}{EDIT}").as_bytes()
    );
}

fn index_is_not_a_note(mut f: Fixture) {
    let mut od = on_demand(&f, Layer::Persona);
    od.id = "index".into();
    f.targets[0].1.on_demand.push(od);
    f.install();
    f.edit("When asked", "changed index");
    assert!(!f.row().actions.contains(&Action::Reclaim));
    assert!(f.staging.head().unwrap().is_none());
}

fn own_copy(mut f: Fixture) {
    use crate::v2::adapter::planner::{self, PhysicalPaths, TargetPlan};
    let source = add_skill(&mut f, SkillInstall::Copy);
    let mut init = Library::init_changeset(&uuid::Uuid::new_v4().to_string(), "common").unwrap();
    let path = "skills/own-guide/SKILL.md";
    init.changes.push(RepoFileChange {
        path: path.into(),
        before: None,
        after: Some(RepoBlob::text(GUIDE)),
    });
    let base = f.staging.commit(&f.lock, &init).unwrap();
    let (i, t) = &f.targets[0];
    let mut r = f.host.render(i, t).unwrap();
    r.plan.ops.retain(|p| matches!(p.op, FileOp::Dir { .. }));
    let dest = r.plan.ops[0].op.path();
    fs::create_dir_all(dest.parent().unwrap()).unwrap();
    f.path = dest.join("SKILL.md");
    let view = HostView::open(&r.scope.write, &r.scope.fields).unwrap();
    let tp = TargetPlan {
        target_id: t.id.clone(),
        plan: r.plan,
        write_scope: r.scope.write,
        read_paths: vec![],
        skills: t.skills.clone(),
    };
    let sources = ScopedView::new(&[PathScope::new(&source).tree("")]).unwrap();
    let merged = planner::plan(
        &[tp],
        &[],
        &PhysicalPaths::from_fs(),
        view.materializer(),
        Some(&sources),
        &Ownership::new(),
    )
    .unwrap();
    f.writer.apply(&f.lock, &merged.changeset).unwrap();
    assert_eq!(f.row().status, Status::Clean);
    f.edit("Own guide", "Edited copy");
    let row = f.row();
    assert_eq!(row.status, Status::Edited);
    let commit = f.resolve(&row, Action::Reclaim).commit.unwrap();
    assert_eq!(
        f.staging.changed(&base, &commit).unwrap(),
        BTreeSet::from([path.into()])
    );
    assert_eq!(
        f.staging.show(&commit, path).unwrap().unwrap(),
        f.native().as_bytes()
    );
    assert_eq!(fs::read_to_string(source.join("SKILL.md")).unwrap(), GUIDE);
    f.resolve(&row, Action::Unmanage);
    let mut next = f.host.render(i, t).unwrap().plan;
    let mut copies = t.skills.clone();
    f.drift().exclude_unmanaged(&mut next, &mut copies).unwrap();
    assert!(copies[0].files.is_empty());
}

fn shared_readers(mut f: Fixture) {
    use crate::v2::adapter::planner::{self, PhysicalPaths, TargetPlan};
    let mut second = f.targets[0].clone();
    second.1.id = "also-reads".into();
    f.targets.push(second);
    // Both instances already share a previously approved takeover.
    f.install();
    let mut plans = vec![];
    for (i, t) in &f.targets {
        let r = f.host.render(i, t).unwrap();
        plans.push(TargetPlan {
            target_id: t.id.clone(),
            plan: r.plan,
            write_scope: r.scope.write,
            read_paths: vec![],
            skills: vec![],
        });
    }
    let scope = f.host.scope(&f.targets[0].0).unwrap();
    let view = HostView::open(&scope.write, &scope.fields).unwrap();
    let merged = planner::plan(
        &plans,
        &[],
        &PhysicalPaths::from_fs(),
        view.materializer(),
        None,
        &f.writer.ownership().unwrap(),
    )
    .unwrap();
    f.writer.apply(&f.lock, &merged.changeset).unwrap();
    f.edit(BEFORE, EDIT);
    let row = f.row();
    assert_eq!(row.other_targets, ["also-reads"]);
    let approved = approve(&f.drift().prepare(&row, Action::Restore).unwrap());
    f.targets[1].1.always[0] = note("desk", "Disagrees.");
    assert_eq!(f.row().status, Status::Blocked);
    assert!(f
        .drift()
        .apply(&row, Action::Restore, &approved, None)
        .is_err());
    assert!(f.native().contains(EDIT));
    f.targets[1].1.always[0] = note("desk", BEFORE);
    f.resolve(&f.row(), Action::Restore);
    assert_eq!(f.writer.ownership().unwrap()[&f.path][0].readers.len(), 2);
}

fn stale_source(f: Fixture) {
    let first = f.seed();
    f.install();
    f.edit(BEFORE, EDIT);
    let row = f.row();
    let approval = approve(&f.drift().prepare(&row, Action::Reclaim).unwrap());
    let incoming = RepoChangeset {
        message: "edit: newer library version".into(),
        parent: Some(first),
        changes: vec![RepoFileChange {
            path: NOTE.into(),
            before: Some(RepoEntry::of(format!("{HEADER}{BEFORE}").as_bytes(), false)),
            after: Some(RepoBlob::text("Newer library version.\n")),
        }],
    };
    let next = f.staging.commit(&f.lock, &incoming).unwrap();
    assert!(f
        .drift()
        .apply(&row, Action::Reclaim, &approval, None)
        .is_err());
    assert_eq!(f.staging.head().unwrap(), Some(next));
    assert!(f.native().contains(EDIT));
}

/// `ApprovedBinding` for this one digest. When it approves a request that needs the device
/// owner, the simulated owner passes the macOS verification for that one request
/// (`owner::testing::approve`); Presence requests script nothing (`tests/v2_owner.rs` covers
/// refusals, `tests/grades` the grade of each operation).
fn approved(
    binding: impl Into<String>,
) -> crate::v2::contract::owner::testing::OwnerPresent<ApprovedBinding> {
    crate::v2::contract::owner::testing::OwnerPresent(ApprovedBinding::new(binding))
}

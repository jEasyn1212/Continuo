//! Skills this machine had before the takeover (docs/m1-interfaces.md §12.18): each shape an
//! imported skill may have is replaced where it is, the same package elsewhere goes, anything
//! that differs from the library stops the preview by name, and an interruption or a revert
//! brings back every byte, link and permission.
use super::{
    c5_revert::{die, Lab, Machine},
    *,
};
use continuo_core::v2::{
    contract::Changeset,
    takeover::{BlockerKind, LinkBehind, TakeoverPreview},
};
use std::cell::Cell;

fn chmod(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

/// A plain skill directory with permissions of its own.
fn plain(dir: &Path, files: &[(&str, &str)]) {
    let _ = fs::remove_file(dir);
    for (path, text) in files {
        let file = dir.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, text).unwrap();
        chmod(&file, 0o640);
    }
    chmod(dir, 0o711);
}

fn relink(target: &Path, link: &Path) {
    let _ = fs::remove_file(link);
    fs::create_dir_all(link.parent().unwrap()).unwrap();
    symlink(target, link).unwrap();
}

const FOLIO: [(&str, &str); 1] = [("SKILL.md", OWN_SKILL_MD)];
const SWATCHES: [(&str, &str); 2] = [
    ("SKILL.md", VENDOR_SKILL_MD),
    ("references/pairs.md", VENDOR_REF_MD),
];
const OTHER: &str = "---\nname: binding\ndescription: Sew a book\n---\nThread the needle.\n";

/// Where each shape stands.
struct Places {
    /// Installed as links.
    links: Vec<PathBuf>,
    /// Installed as copies.
    copies: Vec<PathBuf>,
    /// Import sources elsewhere.
    gone: Vec<PathBuf>,
    /// Nothing of the library.
    kept: Vec<PathBuf>,
}

impl Lab {
    /// Every shape at once, on all three agents.
    fn with_skills() -> (Self, Places) {
        let lab = Self::new();
        let env = &lab.env;
        let (work, personal) = (&env.claude_work, &env.claude_personal);
        let (shared, codex) = (&env.shared_skills, &env.codex_home);
        let hermes = &env.hermes_home;
        let mambo = hermes.join("profiles/mambo");
        // Plain directories, one of them with a subdirectory.
        plain(&work.join("skills/folio"), &FOLIO);
        plain(&mambo.join("skills/swatches"), &SWATCHES);
        chmod(&mambo.join("skills/swatches/references"), 0o750);
        // An empty directory is no difference, and comes back too.
        for dir in [work.join("skills/folio"), mambo.join("skills/swatches")] {
            fs::create_dir(dir.join("drafts")).unwrap();
            chmod(&dir.join("drafts"), 0o755);
        }
        // Only `SKILL.md` is a link.
        plain(&work.join("skills/swatches"), &SWATCHES[1..]);
        relink(
            &env.legacy_my_skills.join(".skills/swatches/SKILL.md"),
            &work.join("skills/swatches/SKILL.md"),
        );
        // One copy, loaded by all three.
        plain(&shared.join("folio"), &FOLIO);
        relink(&shared.join("folio"), &personal.join("skills/folio"));
        relink(&shared.join("folio"), &hermes.join("skills/folio"));
        // The whole directory of an on-demand note is a link.
        let notes = env.home.join("fake-my-core/palette");
        fs::create_dir_all(&notes).unwrap();
        fs::write(notes.join("SKILL.md"), ON_DEMAND_COMMON_MD).unwrap();
        relink(&notes, &personal.join("skills/palette"));
        // The same packages where nothing is installed: a category, a second root, a link.
        plain(&hermes.join("skills/paper/swatches"), &SWATCHES);
        plain(&codex.join("skills/colours"), &SWATCHES);
        relink(
            &env.legacy_my_skills.join(".skills/folio"),
            &mambo.join("skills/paper/folio"),
        );
        relink(
            &env.legacy_my_core.join("refs/palette.md"),
            &hermes.join("skills/paper/colour/SKILL.md"),
        );
        // Somebody else's.
        plain(&hermes.join("skills/paper/binding"), &[("SKILL.md", OTHER)]);
        fs::write(hermes.join("skills/paper/DESCRIPTION.md"), "Paper\n").unwrap();
        fs::write(mambo.join("skills/paper/DESCRIPTION.md"), "Paper\n").unwrap();
        let places = Places {
            links: vec![
                work.join("skills/folio"),
                work.join("skills/swatches"),
                personal.join("skills/folio"),
                personal.join("skills/swatches"),
                shared.join("folio"),
                shared.join("swatches"),
            ],
            copies: vec![
                hermes.join("skills/folio"),
                hermes.join("skills/swatches"),
                mambo.join("skills/folio"),
                mambo.join("skills/swatches"),
            ],
            gone: vec![
                hermes.join("skills/paper/swatches"),
                codex.join("skills/colours"),
                mambo.join("skills/paper/folio"),
                hermes.join("skills/paper/colour"),
            ],
            kept: vec![
                hermes.join("skills/paper/binding/SKILL.md"),
                hermes.join("skills/paper/DESCRIPTION.md"),
                mambo.join("skills/paper/DESCRIPTION.md"),
                env.orca_skill_file.clone(),
                notes.join("SKILL.md"),
                env.legacy_my_skills.join(".skills/folio/SKILL.md"),
                env.legacy_my_skills.join(".skills/swatches/SKILL.md"),
                env.legacy_my_core.join("refs/palette.md"),
            ],
        };
        (lab, places)
    }

    fn look(&self) -> TakeoverPreview {
        self.with(|_| false, |t, _| t.preview().unwrap())
    }

    fn ready(&self) -> TakeoverPreview {
        let preview = self.look();
        assert!(preview.ready, "{:#?}", preview.blockers);
        preview
    }

    fn execute(&self, preview: &TakeoverPreview) -> Result<String> {
        self.with(
            |_| false,
            |t, lock| {
                let binding = preview.binding.as_ref().unwrap();
                let proof = t.authorize_takeover(&app_confirm(binding), preview)?;
                Ok(t.execute(lock, &preview.plan, &proof)?.batch_id)
            },
        )
    }
}

#[test]
fn every_shape_an_imported_skill_has_is_taken_over_and_given_back() {
    let (lab, places) = Lab::with_skills();
    let before = lab.machine();
    let kept: Vec<Vec<u8>> = places.kept.iter().map(|p| fs::read(p).unwrap()).collect();
    let preview = lab.ready();
    assert_eq!(lab.machine(), before, "a preview writes nothing");
    // Every directory that goes is on the page.
    for path in places
        .links
        .iter()
        .chain(&places.copies)
        .chain(&places.gone)
    {
        assert!(
            preview.resources.iter().any(|r| r.path == *path),
            "{path:?} is not on the page"
        );
    }
    for kind in [
        continuo_core::v2::contract::EffectKind::Deletion,
        continuo_core::v2::contract::EffectKind::ExternalReference,
    ] {
        assert!(preview.effects.0.iter().any(|e| e.kind == kind
            && e.path
                .as_deref()
                .is_some_and(|p| p.ends_with("skills/folio"))));
    }

    let batch = lab.take_over();
    let library = &lab.env.worktree;
    for path in &places.links {
        let to = fs::read_link(path).unwrap_or_else(|e| panic!("{path:?}: {e}"));
        assert!(to.starts_with(library), "{path:?} -> {to:?}");
        assert!(path.join("SKILL.md").is_file());
    }
    for path in &places.copies {
        assert!(fs::symlink_metadata(path).unwrap().is_dir(), "{path:?}");
        assert!(fs::symlink_metadata(path.join("SKILL.md"))
            .unwrap()
            .is_file());
    }
    for path in &places.gone {
        assert!(fs::symlink_metadata(path).is_err(), "{path:?} stayed");
    }
    let note = lab.env.claude_personal.join("skills/palette");
    assert!(fs::symlink_metadata(&note).unwrap().is_dir());
    assert!(fs::read_to_string(note.join("SKILL.md"))
        .unwrap()
        .contains(ON_DEMAND_COMMON_BODY));
    for (path, bytes) in places.kept.iter().zip(&kept) {
        assert_eq!(&fs::read(path).unwrap(), bytes, "{path:?}");
    }
    // Looking for write-back and at the status never goes through a link into the library.
    let seen = lab.with(|_| false, |t, _| t.writeback().unwrap());
    assert!(seen.alerts.is_empty(), "{:?}", seen.alerts);

    lab.revert(&batch, &[], |_| false).unwrap();
    let after = lab.machine();
    for (path, node) in &before.0 {
        assert_eq!(after.0.get(path), Some(node), "{path:?}");
    }
    assert_eq!(after, before);
    lab.closed(&batch);
    // The backup stays, and the machine can be taken over again.
    assert!(lab.state().batch(&batch).unwrap().backup_path.is_file());
    lab.ready();
}

thread_local! {
    /// The kind of node step to stop at, and how many of them pass first.
    static STOP: Cell<(&'static str, Option<usize>)> = const { Cell::new(("", None)) };
    static DIES: Cell<bool> = const { Cell::new(false) };
}

/// Takes the machine over in this process until it dies at `step`, a kind and how many of them
/// pass first.
pub(super) fn die_while_taking_over(mut lab: Lab, step: &str) {
    let kinds = [
        "temp", "link", "tempdir", "chmod", "rename", "remove", "readback", "swap",
    ];
    let (kind, n) = step.split_once('#').unwrap();
    let kind = kinds.into_iter().find(|k| *k == kind).unwrap();
    lab.writer = Writer::new(&lab.env.paths).with_fault(stop);
    let preview = lab.ready();
    STOP.set((kind, Some(n.parse().unwrap())));
    DIES.set(true);
    lab.execute(&preview).unwrap();
}

/// The process dies, or the write fails, at one step.
fn stop(phase: &str, step: &str) -> bool {
    let (wanted, Some(left)) = STOP.get() else {
        return false;
    };
    if phase != "node" || step != wanted {
        return false;
    }
    STOP.set((wanted, left.checked_sub(1)));
    left == 0 && (!DIES.get() || die())
}

/// A machine with every shape, about to be taken over by a writer that can be stopped.
struct Stopped {
    lab: Lab,
    places: Places,
    before: Machine,
    preview: TakeoverPreview,
}

impl Stopped {
    fn new() -> Self {
        let (mut lab, places) = Lab::with_skills();
        lab.writer = Writer::new(&lab.env.paths).with_fault(stop);
        Self {
            places,
            before: lab.machine(),
            preview: lab.ready(),
            lab,
        }
    }

    /// Stop at the `n`th `kind`: a failed takeover is undone at once, a killed one by recovery.
    /// What was undone is exactly what was there, so the plan read first stays good. Returns
    /// what was missing at that moment, `None` when the takeover never came that far.
    fn at(&self, kind: &'static str, n: usize, dies: bool) -> Option<Vec<PathBuf>> {
        let at = format!("{kind} #{n}, dies: {dies}");
        let mut missing = Vec::new();
        if !dies {
            STOP.set((kind, Some(n)));
            let run = self.lab.execute(&self.preview);
            if STOP.replace(("", None)).1.is_some() {
                run.unwrap();
                return None;
            }
            let details = run.unwrap_err().details.unwrap();
            assert_eq!(details["rolled_back"], true, "{at}");
        } else if !self.lab.killed("takeover", &format!("{kind}#{n}")) {
            return None;
        } else {
            let now = self.lab.machine();
            let gone =
                |p: &&PathBuf| !now.0.contains_key(*p) && now.0.contains_key(p.parent().unwrap());
            missing.extend(self.before.0.keys().filter(gone).cloned());
            let done = self.lab.with(|_| false, |t, lock| t.recover(lock)).unwrap();
            assert!(
                matches!(done, Some(RecoveryOutcome::RolledBack { .. })),
                "{at}: {done:?}"
            );
        }
        assert_eq!(self.lab.machine(), self.before, "{at}");
        Some(missing)
    }
}

/// The writer's own tests stop at every single step; here it is each kind of step.
#[test]
fn a_takeover_killed_at_any_kind_of_step_is_recovered() {
    let m = Stopped::new();
    for kind in [
        "temp", "link", "tempdir", "chmod", "rename", "remove", "readback",
    ] {
        assert!(m.at(kind, 0, true).is_some(), "no `{kind}`");
    }
    m.lab.execute(&m.preview).unwrap();
}

/// The old directory or link is gone and the new one is not there yet, for each of the agents.
#[test]
fn a_takeover_killed_while_a_skill_changes_places_is_recovered() {
    let m = Stopped::new();
    let (mut swaps, mut missing) = (0, Vec::new());
    while let Some(gone) = m.at("swap", swaps, true) {
        swaps += 1;
        // Only of what has a skill installed again in the end.
        missing.extend(gone.into_iter().filter(|p| !m.places.gone.contains(p)));
    }
    let env = &m.lab.env;
    for root in [&env.claude_work, &env.shared_skills, &env.hermes_home] {
        assert!(missing.iter().any(|p| p.starts_with(root)), "{missing:?}");
    }
}

#[test]
fn a_takeover_that_fails_while_a_skill_changes_places_is_undone_at_once() {
    let m = Stopped::new();
    let mut swaps = 0;
    while m.at("swap", swaps, false).is_some() {
        swaps += 1;
    }
    assert!(swaps > 0);
}

/// One difference at a time: the preview names the file, nothing can be confirmed, and nothing
/// is written.
#[test]
fn whatever_differs_from_the_library_is_named_and_stops_the_takeover() {
    let (lab, _) = Lab::with_skills();
    let env = &lab.env;
    let link = env.claude_work.join("skills/swatches");
    let copy = env.hermes_home.join("profiles/mambo/skills/swatches");
    let other = env.hermes_home.join("skills/paper/swatches");
    lab.ready();
    type Change = Box<dyn Fn(&Path)>;
    let cases: Vec<(&str, &str, Change)> = vec![
        (
            "an extra file",
            "mine.md",
            Box::new(|p| fs::write(p, "mine").unwrap()),
        ),
        (
            "an extra file in a subdirectory",
            "references/mine.md",
            Box::new(|p| fs::write(p, "mine").unwrap()),
        ),
        (
            "changed bytes",
            "references/pairs.md",
            Box::new(|p| fs::write(p, "mine").unwrap()),
        ),
        (
            "an execute bit",
            "references/pairs.md",
            Box::new(|p| chmod(p, 0o750)),
        ),
        (
            "a missing file",
            "references/pairs.md",
            Box::new(|p| fs::remove_file(p).unwrap()),
        ),
        (
            "a link to other text",
            "references/pairs.md",
            Box::new(|p| {
                let to = p.with_file_name("elsewhere");
                relink(&to, p);
            }),
        ),
        (
            "a second name",
            "references/pairs.md",
            Box::new(|p| {
                let kept = p.ancestors().nth(3).unwrap().join("same.md");
                let _ = fs::remove_file(&kept);
                fs::hard_link(p, kept).unwrap();
            }),
        ),
        (
            "a special file",
            "pipe",
            Box::new(|p| {
                let made = std::process::Command::new("mkfifo").arg(p).status();
                assert!(made.unwrap().success());
            }),
        ),
        (
            "a link called like the file Finder leaves",
            ".DS_Store",
            Box::new(|p| relink(&p.with_file_name("SKILL.md"), p)),
        ),
        (
            "a file in a folder called like that",
            ".DS_Store/mine.md",
            Box::new(|p| {
                fs::create_dir(p.parent().unwrap()).unwrap();
                fs::write(p, "mine").unwrap();
            }),
        ),
        (
            "a closed directory",
            "references",
            Box::new(|p| chmod(p, 0o550)),
        ),
    ];
    for (what, file, change) in &cases {
        for dir in [&link, &copy, &other] {
            let saved = dir.with_file_name("saved");
            let status = std::process::Command::new("cp")
                .args(["-Rp", dir.to_str().unwrap(), saved.to_str().unwrap()])
                .status()
                .unwrap();
            assert!(status.success());
            fs::rename(&saved, env.home.join("saved")).unwrap();
            let path = dir.join(file);
            change(&path);
            let before = lab.machine();
            let preview = lab.look();
            assert!(!preview.ready, "{what} in {dir:?}");
            assert!(preview.plan.is_empty() && preview.binding.is_none());
            assert_eq!(
                preview
                    .blockers
                    .iter()
                    .map(|b| b.path.clone().unwrap())
                    .collect::<Vec<_>>(),
                [path.clone()],
                "{what} in {dir:?}: {:#?}",
                preview.blockers
            );
            assert!(preview.blockers[0].detail.contains("swatches"));
            assert_eq!(lab.machine(), before);
            if path.is_dir() {
                chmod(&path, 0o750);
            }
            fs::remove_dir_all(dir).unwrap();
            fs::rename(env.home.join("saved"), dir).unwrap();
        }
    }
    lab.ready();
}

/// Finder was in every skill folder before the takeover, and in the copies after it: nothing
/// stops, nothing is listed, and all of it comes back with the revert.
#[test]
fn what_finder_left_in_the_skill_folders_is_in_nobodys_way() {
    let (lab, places) = Lab::with_skills();
    let real = |p: &&PathBuf| fs::symlink_metadata(p).is_ok_and(|m| m.is_dir());
    let finder = |dir: &Path| fs::write(dir.join(".DS_Store"), "Bud1").unwrap();
    let folders: Vec<&PathBuf> = places
        .links
        .iter()
        .chain(&places.copies)
        .chain(&places.gone)
        .filter(real)
        .collect();
    for dir in &folders {
        finder(dir);
        let inner = dir.join("references");
        if inner.is_dir() {
            finder(&inner);
        }
    }
    let before = lab.machine();
    let preview = lab.ready();
    for r in &preview.resources {
        assert!(!r.path.ends_with(".DS_Store"), "{:?}", r.path);
    }
    let said = format!("{:?} {:?}", preview.summary, preview.effects);
    assert!(!said.contains(".DS_Store"), "{said}");

    let batch = lab.take_over();
    for path in &places.links {
        assert!(fs::read_link(path).is_ok(), "{path:?}");
    }
    for path in &places.gone {
        assert!(fs::symlink_metadata(path).is_err(), "{path:?} stayed");
    }
    // A folder that stays keeps it.
    for path in places.copies.iter().filter(|p| folders.contains(p)) {
        assert!(path.join(".DS_Store").is_file(), "{path:?}");
    }
    for path in &places.copies {
        finder(path);
    }
    let preview = lab.preview(&batch, &[]).unwrap();
    assert!(preview.ready, "{:?}", preview.external_conflicts);
    // What is confirmed is the whole plan; what is shown leaves it out.
    let said = format!(
        "{:?} {:?} {:?}",
        preview.summary, preview.effects, preview.restore_paths
    );
    assert!(!said.contains(".DS_Store"), "{said}");
    lab.revert(&batch, &[], |_| false).unwrap();
    assert_eq!(lab.machine(), before);
    lab.closed(&batch);
}

/// After the takeover somebody puts a directory of their own where a link was: it is one
/// decision, and nothing of the earlier directory is mixed into it.
#[test]
fn a_directory_put_in_place_of_a_link_is_kept_whole() {
    let (lab, _) = Lab::with_skills();
    let before = lab.machine();
    let batch = lab.take_over();
    let place = lab.env.claude_work.join("skills/swatches");
    fs::remove_file(&place).unwrap();
    plain(&place, &[("SKILL.md", OTHER)]);
    chmod(&place, 0o700);
    let preview = lab.preview(&batch, &[]).unwrap();
    assert!(!preview.ready);
    assert_eq!(preview.external_conflicts, [place.clone()]);
    let report = lab
        .revert(&batch, std::slice::from_ref(&place), |_| false)
        .unwrap();
    assert!(report.kept_paths.contains(&place));
    let (mut now, mut then) = (lab.machine(), before);
    assert_eq!(fs::read_to_string(place.join("SKILL.md")).unwrap(), OTHER);
    assert!(!place.join("references").exists());
    now.0.retain(|p, _| !p.starts_with(&place));
    then.0.retain(|p, _| !p.starts_with(&place));
    assert_eq!(now, then);
    lab.closed(&batch);
}

/// Permissions somebody gave a directory after the takeover are not undone unasked: one the
/// takeover made, one Continuo installed later, and one it left alone.
#[test]
fn a_directory_whose_permissions_changed_after_the_takeover_is_the_persons_call() {
    let (lab, _) = Lab::with_skills();
    let before = lab.machine();
    let batch = lab.take_over();
    let made = lab.env.hermes_home.join("skills/folio");
    let later = lab.env.claude_work.join("skills/folio");
    let alone = lab.env.hermes_home.join("profiles/mambo/skills/swatches");
    let mode = |path: &Path| fs::symlink_metadata(path).unwrap().permissions().mode() & 0o7777;
    assert_eq!((mode(&made), mode(&alone)), (0o700, 0o711));
    // A directory before the takeover, a link after it, and a directory again.
    let mut fragments = lab.writer.ownership().unwrap()[&later].clone();
    let copy = NodeState::DirMode { mode: 0o700 };
    fragments[0].sha256 = Some(copy.sha256());
    let change = FileChange {
        path: later.clone(),
        before: Some(NodeState::Symlink {
            target: fs::read_link(&later).unwrap(),
        }),
        after: Some(copy),
        fragments,
    };
    let changes = Changeset {
        changes: vec![change],
        reverts: None,
        links: Vec::new(),
    };
    let written = lab.writer.apply(&lab.env.lock(), &changes).unwrap();
    assert_eq!(written.unwrap().writes, 1);
    assert!(lab.preview(&batch, &[]).unwrap().ready);

    for dir in [&made, &later, &alone] {
        chmod(dir, 0o750);
    }
    let preview = lab.preview(&batch, &[]).unwrap();
    assert!(!preview.ready);
    let mut changed = vec![made.clone(), later.clone()];
    changed.sort();
    assert_eq!(preview.external_conflicts, changed);

    // Put back, one goes back with the rest; kept, only what is in the other does.
    chmod(&made, 0o700);
    let preview = lab.preview(&batch, &[]).unwrap();
    assert_eq!(preview.external_conflicts, [later.clone()]);
    lab.revert(&batch, std::slice::from_ref(&later), |_| false)
        .unwrap();
    for dir in [&later, &alone] {
        assert_eq!(mode(dir), 0o750, "{dir:?}");
        chmod(dir, 0o711);
    }
    assert_eq!(lab.machine(), before);
    lab.closed(&batch);
}

/// Links of an earlier tool that only lead to a folder, or a text, called like something in the
/// library: they are not the import, whatever stands behind them, and stay.
#[test]
fn a_link_that_only_leads_to_a_name_of_the_library_stays() {
    let (lab, _) = Lab::with_skills();
    let env = &lab.env;
    let tool = env.home.join("another-tool");
    plain(&tool.join("folio"), &[("SKILL.md", OTHER)]);
    plain(&tool.join("notes"), &[("palette.md", OTHER)]);
    let whole = env.hermes_home.join("skills/paper/binding-two");
    let single = env.hermes_home.join("skills/paper/sewing/SKILL.md");
    relink(&tool.join("folio"), &whole);
    relink(&tool.join("notes/palette.md"), &single);
    let before = lab.machine();
    let preview = lab.ready();
    let kept: Vec<&PathBuf> = preview.kept_links.iter().map(|l| &l.path).collect();
    assert_eq!(kept, [&whole, &single]);
    assert_eq!(
        preview.kept_links[0].original_target.as_ref(),
        Some(&tool.join("folio"))
    );
    assert!(!preview
        .resources
        .iter()
        .any(|r| r.path == whole || r.path == single));
    let batch = lab.take_over();
    for link in [&whole, &single] {
        assert_eq!(lab.machine().0.get(link), before.0.get(link), "{link:?}");
    }
    lab.revert(&batch, &[], |_| false).unwrap();
    assert_eq!(lab.machine(), before);
}

/// Links under a name of the library: outside what may be read they are only listed by where
/// they point; inside, other content is no reason to let them go either. The person decides.
#[test]
fn a_link_with_a_name_of_the_library_goes_when_checked_or_chosen() {
    let (mut lab, _) = Lab::with_skills();
    lab.ready();
    let env = &lab.env;
    let other = env.home.join("another-tool");
    plain(&other.join("folio"), &[("SKILL.md", OTHER)]);
    fs::write(other.join("palette.md"), ON_DEMAND_COMMON_MD).unwrap();
    // Where a skill is installed, where a note is, and where nothing is.
    let installed = env.hermes_home.join("skills/folio");
    let note = env.claude_work.join("skills/palette/SKILL.md");
    let second = env.codex_home.join("skills/folio");
    let away = env.hermes_home.join("skills/paper/palette/SKILL.md");
    relink(&other.join("folio"), &installed);
    relink(&other.join("palette.md"), &note);
    relink(&other.join("folio"), &second);
    relink(&other.join("palette.md"), &away);
    let links = [&installed, &note, &second, &away];
    let before = lab.machine();
    let stopped = |lab: &Lab, links: &[&PathBuf]| {
        let preview = lab.look();
        assert!(!preview.ready && preview.plan.is_empty());
        let mut named: Vec<&PathBuf> = preview.blockers.iter().flat_map(|b| &b.path).collect();
        let mut links = links.to_vec();
        named.sort();
        links.sort();
        assert_eq!(named, links, "{:#?}", preview.blockers);
        for b in &preview.blockers {
            assert_eq!(b.kind, BlockerKind::UnverifiedLink);
            let to = fs::read_link(b.path.as_ref().unwrap()).unwrap();
            assert_eq!(b.link.as_ref(), Some(&to));
        }
        assert_eq!(lab.machine(), before);
        preview
    };
    // The note's text is the library's, but nobody let Continuo read there.
    let preview = stopped(&lab, &links);
    assert!(preview
        .blockers
        .iter()
        .all(|b| b.behind == Some(LinkBehind::Unread) && b.detail.contains("没有批准读取")));
    lab.approved.push(other.clone());
    let preview = stopped(&lab, &[&installed, &second]);
    assert!(preview
        .blockers
        .iter()
        .all(|b| b.behind == Some(LinkBehind::Different) && b.detail.contains("对不上")));

    lab.approved.pop();
    lab.chosen = links[1..].iter().map(|p| (*p).clone()).collect();
    stopped(&lab, &[&installed]);
    lab.chosen.insert(installed.clone());
    let preview = lab.ready();
    let going: Vec<&PathBuf> = preview.replaced_links.iter().map(|l| &l.path).collect();
    assert_eq!(going.len(), 4);
    assert!(links.iter().all(|link| going.contains(link)));
    let batch = lab.take_over();
    let now = lab.machine().0;
    assert!(fs::symlink_metadata(&installed).unwrap().is_dir());
    assert!(fs::symlink_metadata(&note).unwrap().is_file());
    assert!(!now.contains_key(&second) && !now.contains_key(&away));
    for (path, node) in before.0.iter().filter(|(p, _)| p.starts_with(&other)) {
        assert_eq!(now.get(path), Some(node), "{path:?}");
    }
    lab.revert(&batch, &[], |_| false).unwrap();
    assert_eq!(lab.machine(), before);
}

/// A file of a package may be a link. It is compared only when the place it finally leads to may
/// be read; anywhere else it is named, even though the text behind it is the library's.
#[test]
fn a_link_inside_a_package_is_read_only_where_the_person_allowed_it() {
    let (mut lab, _) = Lab::with_skills();
    let env = &lab.env;
    let outside = env.home.join("private/pairs.md");
    fs::create_dir_all(outside.parent().unwrap()).unwrap();
    fs::write(&outside, VENDOR_REF_MD).unwrap();
    // Straight out, and by way of a link the agent's own directory holds.
    let installed = env.claude_work.join("skills/swatches/references/pairs.md");
    let second = env
        .hermes_home
        .join("skills/paper/swatches/references/pairs.md");
    let step = env.hermes_home.join("skills/paper/pairs.md");
    relink(&outside, &installed);
    relink(&outside, &step);
    relink(Path::new("../../pairs.md"), &second);
    let before = lab.machine();
    let preview = lab.look();
    assert!(!preview.ready);
    let named: Vec<_> = preview
        .blockers
        .iter()
        .map(|b| (b.kind, b.path.as_ref()))
        .collect();
    assert_eq!(
        named,
        [
            (BlockerKind::UnverifiedLink, Some(&installed)),
            (BlockerKind::HandEdit, Some(&second)),
        ]
    );
    assert_eq!(preview.blockers[0].link.as_ref(), Some(&outside));

    // Where a skill is installed the person may let the link go, but nothing else that differs.
    fs::remove_dir_all(env.hermes_home.join("skills/paper/swatches")).unwrap();
    lab.chosen.insert(installed.clone());
    assert_eq!(lab.ready().replaced_links[0].path, installed);
    let extra = installed.with_file_name("mine.md");
    relink(&outside, &extra);
    lab.chosen.insert(extra.clone());
    let preview = lab.look();
    assert_eq!(preview.blockers.len(), 1);
    assert_eq!(
        preview.blockers[0].kind,
        BlockerKind::HandEdit,
        "{:#?}",
        preview.blockers
    );
    assert_eq!(preview.blockers[0].path.as_ref(), Some(&extra));
    fs::remove_file(&extra).unwrap();

    // The folder was named for the import: compared, and nobody is asked.
    lab.chosen.clear();
    lab.approved.push(outside.parent().unwrap().into());
    assert!(lab.ready().replaced_links.is_empty());
    assert_eq!(lab.machine().0.get(&outside), before.0.get(&outside));

    // The directory that holds the skills is itself somewhere else: nothing there is looked at.
    let shelf = env.claude_personal.join("skills");
    fs::rename(&shelf, env.home.join("moved-skills")).unwrap();
    relink(&env.home.join("moved-skills"), &shelf);
    let preview = lab.look();
    let kinds: Vec<_> = preview.blockers.iter().map(|b| b.kind).collect();
    assert_eq!(kinds, [BlockerKind::PlannerConflict]);
}

/// The writer never writes set-ID and sticky bits, so a file that has one could not come back:
/// the takeover stops at the preview, whether the file goes, is replaced or only gets a block.
#[test]
fn a_file_with_special_permission_bits_stops_the_preview() {
    let (lab, _) = Lab::with_skills();
    let env = &lab.env;
    lab.ready();
    for path in [
        env.claude_work.join("skills/folio/SKILL.md"),
        env.hermes_home.join("skills/paper/swatches/SKILL.md"),
        env.claude_work.join("CLAUDE.md"),
        env.home.join(".claude.json"),
    ] {
        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        chmod(&path, 0o1000 | mode);
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o7777,
            0o1000 | mode
        );
        let before = lab.machine();
        let preview = lab.look();
        assert!(!preview.ready && preview.plan.is_empty(), "{path:?}");
        let named: Vec<_> = preview.blockers.iter().map(|b| b.path.as_ref()).collect();
        assert_eq!(named, [Some(&path)], "{:#?}", preview.blockers);
        assert!(preview.blockers[0].detail.contains("特殊权限位"));
        assert_eq!(lab.machine(), before);
        chmod(&path, mode);
    }
    // What can be taken over can be given back.
    let before = lab.machine();
    let batch = lab.take_over();
    lab.revert(&batch, &[], |_| false).unwrap();
    assert_eq!(lab.machine(), before);
}

/// The words that say why a file with another name is not written, and what helps.
fn names_the_other_name(text: &str, path: &str) {
    for word in [path, "硬链接", "所以 Continuo 不改", "另存一份，再放回原处"] {
        assert!(text.contains(word), "{word} in {text}");
    }
}

/// The writer refuses such a file, so the preview does: nobody confirms first. A copy put in its
/// place is all it takes.
#[test]
fn a_file_with_another_name_stops_the_preview() {
    let (lab, _) = Lab::with_skills();
    let env = &lab.env;
    let other = env.home.join("another-name");
    let binding = lab.ready().binding.unwrap();
    let connections = env.home.join(".claude.json");
    let stops = |path: &Path| {
        fs::hard_link(path, &other).unwrap();
        let before = lab.machine();
        let preview = lab.look();
        assert!(!preview.ready && preview.plan.is_empty(), "{path:?}");
        let named: Vec<_> = preview.blockers.iter().map(|b| b.path.as_deref()).collect();
        assert_eq!(named, [Some(path)], "{:#?}", preview.blockers);
        let kind = preview.blockers[0].kind;
        assert_eq!(kind, BlockerKind::HandEdit, "{:#?}", preview.blockers);
        let at = path.to_str().unwrap();
        names_the_other_name(&preview.blockers[0].detail, at);
        let refused = lab.with(
            |_| false,
            |t, _| t.authorize_takeover(&app_confirm(&binding), &preview),
        );
        let e = refused.unwrap_err();
        assert_eq!(e.code, "blocked");
        names_the_other_name(&e.message, at);
        assert_eq!(lab.machine(), before);

        let copy = path.with_file_name("a-copy");
        fs::copy(path, &copy).unwrap();
        fs::rename(&copy, path).unwrap();
        lab.ready();
        fs::remove_file(&other).unwrap();
    };
    for path in [
        env.claude_work.join("CLAUDE.md"),
        env.codex_home.join("AGENTS.md"),
        connections.clone(),
        // One that is replaced by a link, one inside a copy, one that goes.
        env.claude_work.join("skills/folio/SKILL.md"),
        (env.hermes_home).join("profiles/mambo/skills/swatches/references/pairs.md"),
        env.hermes_home.join("skills/paper/swatches/SKILL.md"),
    ] {
        stops(&path);
    }
    let before = lab.machine();
    let batch = lab.take_over();
    let text = fs::read(&connections).unwrap();
    lab.revert(&batch, &[], |_| false).unwrap();
    assert_eq!(lab.machine(), before);
    // The same when nothing changes in it.
    fs::write(&connections, &text).unwrap();
    stops(&connections);
    assert_eq!(fs::read(&connections).unwrap(), text);
}

/// One that gets another name after the preview, before and after the check under the lock.
#[test]
fn another_name_that_comes_later_stops_the_takeover_and_is_named() {
    let (lab, _) = Lab::with_skills();
    let path = lab.env.codex_home.join("AGENTS.md");
    let other = lab.env.home.join("another-name");
    let before = lab.machine();
    for (step, code) in [("after_pause", "blocked"), ("before_apply", "io_error")] {
        let preview = lab.ready();
        let late = |at: &str| {
            if at == step {
                fs::hard_link(&path, &other).unwrap();
            }
            false
        };
        let ran = lab.with(late, |t, lock| {
            let caller = app_confirm(preview.binding.as_ref().unwrap());
            let proof = t.authorize_takeover(&caller, &preview)?;
            t.execute(lock, &preview.plan, &proof)
        });
        let e = ran.unwrap_err();
        assert_eq!(e.code, code, "{e}");
        let shown = match code {
            "blocked" => path.to_str().unwrap(),
            _ => "~/.codex/AGENTS.md",
        };
        names_the_other_name(&e.message, shown);
        if code == "io_error" {
            let details = e.details.unwrap();
            assert_eq!(details["rolled_back"], true);
            assert_eq!(details["path"], shown);
            names_the_other_name(&format!("{shown}：{}", details["reason"]), shown);
        }
        fs::remove_file(&other).unwrap();
        assert_eq!(lab.machine(), before, "{step}");
    }
    lab.take_over();
}

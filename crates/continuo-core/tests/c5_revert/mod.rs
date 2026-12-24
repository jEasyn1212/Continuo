//! `local.takeover_revert` when it does not go through at once: a failure in the middle, a
//! process that dies, files changed since the takeover, and the retry that finishes it.
use super::*;
use continuo_core::v2::takeover::{RevertPreview, RevertReport};
use std::{
    cell::Cell,
    panic::{catch_unwind, AssertUnwindSafe},
};

const STEPS: [&str; 3] = [
    "before_revert_apply",
    "after_revert_apply",
    "after_revert_checkout",
];
const EDIT: &str = "Hand edit made after takeover!\n";

pub(super) struct Lab {
    pub env: ThreeAgentEnv,
    pub legacy: MockLegacy,
    pub writer: Writer,
    /// Folders the person let the import read.
    pub approved: Vec<PathBuf>,
    /// Links the person chose to have moved away.
    pub chosen: BTreeSet<PathBuf>,
}

/// Everything a takeover or a revert may change, permanent backups and journals aside.
pub(super) type Machine = (
    BTreeMap<PathBuf, Option<NodeState>>,
    continuo_core::v2::contract::Ownership,
    Option<Vec<u8>>,
    Option<String>,
);

impl Lab {
    pub fn new() -> Self {
        let env = ThreeAgentEnv::new();
        let writer = env.writer();
        Self {
            approved: env.approved(),
            chosen: BTreeSet::new(),
            env,
            legacy: MockLegacy::with_controllable_auto(),
            writer,
        }
    }

    /// Run `f` with a fresh coordinator, as a new process would; `fault` answers its steps.
    pub fn with<T>(
        &self,
        fault: impl Fn(&str) -> bool,
        f: impl FnOnce(&Takeover<'_>, &TxLock) -> T,
    ) -> T {
        let env = &self.env;
        let mut hooks = TestHooks::new(env, &self.legacy);
        hooks.approved = self.approved.clone();
        hooks.chosen = self.chosen.clone();
        hooks.on_fault = Some(Box::new(fault));
        let takeover = Takeover {
            paths: &env.paths,
            guard: &env.guard,
            staging: &env.staging,
            writer: &self.writer,
            host: &env.host,
            worktree: &env.worktree,
            hooks: &hooks,
            now: NOW,
        };
        let lock = env.lock();
        f(&takeover, &lock)
    }

    pub fn take_over(&self) -> String {
        self.with(
            |_| false,
            |t, lock| {
                let preview = t.preview().unwrap();
                let proof = t
                    .authorize_takeover(&app_confirm(preview.binding.as_ref().unwrap()), &preview)
                    .unwrap();
                t.execute(lock, &preview.plan, &proof).unwrap().batch_id
            },
        )
    }

    pub fn preview(&self, batch: &str, keep: &[PathBuf]) -> Result<RevertPreview> {
        self.with(|_| false, |t, _| t.preview_revert(batch, keep))
    }

    pub fn revert(
        &self,
        batch: &str,
        keep: &[PathBuf],
        fault: impl Fn(&str) -> bool,
    ) -> Result<RevertReport> {
        self.with(fault, |t, lock| {
            let preview = t.preview_revert(batch, keep)?;
            assert!(preview.ready, "{:?}", preview.external_conflicts);
            let proof =
                t.authorize_revert(&app_confirm(preview.binding.as_ref().unwrap()), &preview)?;
            t.revert(lock, batch, keep, &proof)
        })
    }

    pub fn state(&self) -> continuo_core::v2::takeover::TakeoverState {
        self.with(|_| false, |t, _| t.state().unwrap())
    }

    pub fn machine(&self) -> Machine {
        let env = &self.env;
        let mut files = snapshot_tree(&env.home);
        files
            .retain(|p, _| !p.starts_with(env.paths.config_dir()) && !p.starts_with(&env.worktree));
        (
            files,
            self.writer
                .ownership()
                .unwrap()
                .into_iter()
                .filter(|(_, f)| !f.is_empty())
                .collect(),
            fs::read(Ledger::path(&env.paths)).ok(),
            env.staging.worktree_head(&env.worktree).unwrap(),
        )
    }

    pub fn claude_md(&self) -> PathBuf {
        self.env.claude_work.join("CLAUDE.md")
    }

    /// A revert whose undo meets an external edit: some files are back, one is neither.
    pub fn incomplete(&self, batch: &str) {
        let edited = self.claude_md();
        let err = self
            .revert(batch, &[], |step| {
                step == "after_revert_apply" && {
                    fs::write(&edited, EDIT).unwrap();
                    true
                }
            })
            .unwrap_err();
        assert!(Code::ExternalChange.is(&err), "{err}");
        assert_eq!(err.details.as_ref().unwrap()["status"], "退回未完成");
        assert_eq!(fs::read_to_string(&edited).unwrap(), EDIT);
        let state = self.state();
        let mark = state.revert_incomplete.unwrap();
        assert_eq!(mark.paths, [edited]);
        assert_eq!(
            state.batches.last().unwrap().status,
            BatchStatus::RevertIncomplete
        );
        assert!(state.background_paused && state.legacy_paused && state.pending.is_none());
    }

    /// The landings on record as given back.
    pub fn given_back(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .state()
            .given_back
            .into_iter()
            .map(|g| g.target)
            .collect();
        out.sort();
        out
    }

    /// The landings of `batch`.
    pub fn targets(&self, batch: &str) -> Vec<String> {
        let mut out = self.state().batch(batch).unwrap().targets.clone();
        out.sort();
        out
    }

    /// The batch is given back and nothing of the attempts is left.
    pub fn closed(&self, batch: &str) {
        let state = self.state();
        assert!(state.revert_incomplete.is_none() && state.pending.is_none());
        assert!(state.active_batch.is_none() && !state.writer_switched);
        assert_eq!(self.given_back(), self.targets(batch));
        assert!(state.catch_up, "the next round brings the worktree forward");
        assert!(!state.background_paused && !state.legacy_paused);
        assert!(state.writeback_alerts.is_empty() && state.paused_targets.is_empty());
        assert_eq!(state.batch(batch).unwrap().status, BatchStatus::Reverted);
        assert!(state.batch(batch).unwrap().backup_path.is_file());
        assert!(self.writer.switch_pending().unwrap().is_none());
        assert!(Status::load(&self.env.paths).unwrap().paused.is_none());
        assert_eq!(
            self.legacy.auto_state("fake-launchd-sync"),
            Some(LegacyEntryState::Active)
        );
    }
}

/// A failure at any step puts back what this attempt wrote: the takeover stays live as it was,
/// nothing is marked, and the same revert goes through afterwards.
#[test]
fn a_failed_revert_puts_the_whole_batch_back_and_can_be_tried_again() {
    let lab = Lab::new();
    let before = lab.machine();
    let batch = lab.take_over();
    let taken = lab.machine();
    assert_ne!(taken.0, before.0);
    let state = lab.state();
    for step in STEPS {
        let err = lab.revert(&batch, &[], |s| s == step).unwrap_err();
        assert_eq!(err.details.as_ref().unwrap()["rolled_back"], true, "{step}");
        assert_eq!(lab.machine(), taken, "{step}");
        assert_eq!(lab.state(), state, "{step}");
        assert!(lab.writer.switch_pending().unwrap().is_none(), "{step}");
        assert_eq!(
            lab.legacy.auto_state("fake-launchd-sync"),
            Some(LegacyEntryState::Paused)
        );
    }
    let report = lab.revert(&batch, &[], |_| false).unwrap();
    assert!(report.kept_paths.is_empty());
    assert_eq!(lab.machine(), before);
    lab.closed(&batch);
}

/// The record as it is on disk, while the lock is held.
fn recorded(lab: &Lab) -> Vec<String> {
    let state = continuo_core::v2::takeover::store::load_state(&lab.env.paths).unwrap();
    let mut out: Vec<String> = state.given_back.into_iter().map(|g| g.target).collect();
    out.sort();
    out
}

/// The process dies at each step. Recovery finishes the revert or puts it back whole; either
/// way the batch ends as it was before the takeover.
#[test]
fn a_revert_killed_at_any_step_is_recovered_whole() {
    for step in STEPS {
        let lab = Lab::new();
        let before = lab.machine();
        let batch = lab.take_over();
        let taken = lab.machine();
        let all = lab.targets(&batch);
        assert_eq!(lab.given_back(), Vec::<String>::new());
        let died = catch_unwind(AssertUnwindSafe(|| {
            lab.revert(&batch, &[], |s| {
                // On record before the first file is written.
                assert_eq!(recorded(&lab), all, "{s}");
                assert_ne!(s, step, "the process dies here");
                false
            })
        }));
        assert!(died.is_err(), "{step}");
        assert!(lab.state().pending.is_some(), "{step}");
        assert_eq!(lab.given_back(), all, "{step}");
        match lab.with(|_| false, |t, lock| t.recover(lock)).unwrap() {
            // Everything was back already when it died.
            Some(RecoveryOutcome::Completed { .. }) => assert_ne!(step, STEPS[0]),
            Some(RecoveryOutcome::RolledBack { .. }) => {
                assert_eq!(lab.machine(), taken, "{step}");
                // Still taken over: nothing was given back.
                assert_eq!(lab.given_back(), Vec::<String>::new(), "{step}");
                assert!(lab.state().pending.is_none() && lab.state().revert_incomplete.is_none());
                lab.revert(&batch, &[], |_| false).unwrap();
            }
            other => panic!("{step}: {other:?}"),
        }
        assert_eq!(lab.machine(), before, "{step}");
        lab.closed(&batch);
    }
}

/// `退回未完成` is not a dead end: every file is judged by its bytes now, `keep` leaves exactly
/// the files the preview lists as changed, and nothing else is ever left or overwritten.
#[test]
fn an_unfinished_revert_is_finished_with_the_files_to_keep() {
    let lab = Lab::new();
    let before = lab.machine();
    let batch = lab.take_over();
    lab.incomplete(&batch);
    let stopped = lab.machine();
    let state = lab.state();
    let edited = lab.claude_md();

    // Another takeover waits for it.
    let blocked = lab.with(|_| false, |t, _| t.preview().unwrap());
    assert!(blocked
        .blockers
        .iter()
        .any(|b| b.kind == BlockerKind::RevertIncomplete));

    let preview = lab.preview(&batch, &[]).unwrap();
    assert!(!preview.ready && preview.binding.is_none());
    assert_eq!(preview.external_conflicts, [edited.clone()]);
    assert!(preview
        .already_restored
        .contains(&lab.env.codex_home.join("AGENTS.md")));
    // Only what is listed may be kept.
    for extra in [
        lab.env.codex_home.join("AGENTS.md"),
        lab.env.orca_skill_file.clone(),
    ] {
        let err = lab
            .preview(&batch, &[edited.clone(), extra.clone()])
            .unwrap_err();
        assert!(Code::InvalidParams.is(&err), "{err}");
        let details = err.details.unwrap();
        assert_eq!(details["paths"], serde_json::json!([extra]));
        assert_eq!(details["allowed"], serde_json::json!([edited]));
    }
    // The confirmation covers the list of kept files.
    let kept = lab.preview(&batch, std::slice::from_ref(&edited)).unwrap();
    assert!(kept.ready);
    assert_eq!(kept.kept, [edited.clone()]);
    let stale = lab.with(
        |_| false,
        |t, lock| {
            let proof = t
                .authorize_revert(&app_confirm(kept.binding.as_ref().unwrap()), &kept)
                .unwrap();
            t.revert(lock, &batch, &[], &proof).unwrap_err()
        },
    );
    assert!(Code::ExternalChange.is(&stale), "{stale}");
    assert_eq!(fs::read_to_string(&edited).unwrap(), EDIT);
    assert_eq!(lab.machine(), stopped);

    // A retry that fails in the middle leaves the mark and everything else as it was.
    for step in STEPS {
        let err = lab
            .revert(&batch, std::slice::from_ref(&edited), |s| s == step)
            .unwrap_err();
        assert_eq!(err.details.as_ref().unwrap()["rolled_back"], true, "{step}");
        assert_eq!(lab.machine(), stopped, "{step}");
        let now = lab.state();
        assert_eq!(
            now.revert_incomplete.as_ref().unwrap().paths,
            state.revert_incomplete.as_ref().unwrap().paths,
            "{step}"
        );
        assert!(now.background_paused && now.pending.is_none(), "{step}");
        assert!(Status::load(&lab.env.paths).unwrap().paused.is_some());
    }

    let report = lab
        .revert(&batch, std::slice::from_ref(&edited), |_| false)
        .unwrap();
    assert_eq!(report.kept_paths, [edited.clone()]);
    assert!(!report.restored_paths.contains(&edited));
    assert!(report.backup_preserved.is_file());
    let mut expected = before;
    let mode = match &expected.0[&edited] {
        Some(NodeState::File { mode, .. }) => *mode,
        _ => unreachable!(),
    };
    // Its bytes stay; so does the mode it had when the revert stopped.
    let now = lab.machine();
    match &now.0[&edited] {
        Some(NodeState::File { content, .. }) => assert_eq!(content, EDIT.as_bytes()),
        _ => unreachable!(),
    }
    expected
        .0
        .insert(edited.clone(), now.0[&edited].clone())
        .unwrap();
    assert_eq!(mode, 0o640);
    assert_eq!(now, expected);
    lab.closed(&batch);
    // The dead end is gone: the machine can be taken over again.
    let again = lab.with(|_| false, |t, _| t.preview().unwrap());
    assert!(
        !again
            .blockers
            .iter()
            .any(|b| b.kind == BlockerKind::RevertIncomplete),
        "{:?}",
        again.blockers
    );
}

/// Without `keep`: the person puts the file back, either as the takeover left it or as it was
/// before, and the retry finishes with everything as it was before the takeover.
#[test]
fn an_unfinished_revert_is_finished_once_the_file_is_put_back() {
    for to_takeover in [true, false] {
        let lab = Lab::new();
        let before = lab.machine();
        let batch = lab.take_over();
        let edited = lab.claude_md();
        let taken = fs::read(&edited).unwrap();
        lab.incomplete(&batch);
        let Some(NodeState::File { content, mode }) = before.0[&edited].clone() else {
            unreachable!()
        };
        fs::write(&edited, if to_takeover { &taken } else { &content }).unwrap();
        fs::set_permissions(&edited, fs::Permissions::from_mode(mode)).unwrap();
        let preview = lab.preview(&batch, &[]).unwrap();
        assert!(preview.ready, "{:?}", preview.external_conflicts);
        assert_eq!(preview.already_restored.contains(&edited), !to_takeover);
        assert_eq!(preview.restore_paths.contains(&edited), to_takeover);
        lab.revert(&batch, &[], |_| false).unwrap();
        assert_eq!(lab.machine(), before, "{to_takeover}");
        lab.closed(&batch);
    }
}

/// A takeover that failed and could not be rolled back past an external edit is finished by the
/// same operation: it was never live, so there is only its files to give back.
#[test]
fn a_takeover_that_could_not_be_rolled_back_is_given_back_too() {
    let lab = Lab::new();
    let before = lab.machine();
    let edited = lab.claude_md();
    let err = lab.with(
        |step| match step {
            "after_checkout" => true,
            "before_recovery" => {
                fs::write(&edited, EDIT).unwrap();
                false
            }
            _ => false,
        },
        |t, lock| {
            let preview = t.preview().unwrap();
            let proof = t
                .authorize_takeover(&app_confirm(preview.binding.as_ref().unwrap()), &preview)
                .unwrap();
            t.execute(lock, &preview.plan, &proof).unwrap_err()
        },
    );
    assert_eq!(err.details.as_ref().unwrap()["status"], "退回未完成");
    let batch = lab.state().revert_incomplete.unwrap().batch_id;
    let preview = lab.preview(&batch, &[]).unwrap();
    assert_eq!(preview.external_conflicts, [edited.clone()]);
    lab.revert(&batch, std::slice::from_ref(&edited), |_| false)
        .unwrap();
    let mut now = lab.machine();
    assert_eq!(fs::read_to_string(&edited).unwrap(), EDIT);
    now.0.insert(edited.clone(), before.0[&edited].clone());
    assert_eq!(now, before);
    lab.closed(&batch);
}

/// One alert per batch, file and mark: looking again writes nothing, and when the mark is gone
/// so are the alert and the pause.
#[test]
fn write_back_alerts_are_recorded_once_and_lifted_with_the_mark() {
    let lab = Lab::new();
    lab.take_over();
    let state_file = lab.env.paths.takeover_state().join("state.json");
    let path = lab.claude_md();
    let clean = fs::read(&path).unwrap();
    let mut marked = clean.clone();
    marked.extend_from_slice(format!("\n{MY_HUB_START}\nold\n{MY_HUB_END}\n").as_bytes());
    fs::write(&path, &marked).unwrap();

    // Looking records nothing.
    let untouched = fs::read(&state_file).unwrap();
    let seen = lab.with(|_| false, |t, _| t.writeback().unwrap());
    assert_eq!(seen.alerts.len(), 2);
    assert_eq!(fs::read(&state_file).unwrap(), untouched);

    let detect = || lab.with(|_| false, |t, lock| t.detect_writeback(lock).unwrap());
    let first = detect();
    assert_eq!(first, seen);
    assert_eq!(first.paused_targets, ["claude-work"]);
    let recorded = fs::read(&state_file).unwrap();
    // The file moves on, the marks stay: the same two alerts, first seen when they were.
    marked.extend_from_slice(b"one more line\n");
    fs::write(&path, &marked).unwrap();
    assert_eq!(detect(), first);
    assert_eq!(fs::read(&state_file).unwrap(), recorded);
    assert!(Status::load(&lab.env.paths).unwrap().paused.is_some());

    // What an earlier release appended over and over is one alert again.
    let mut state = lab.state();
    state.writeback_alerts = [first.alerts.clone(), first.alerts.clone()].concat();
    state.paused_targets.insert("codex".into());
    lab.with(
        |_| false,
        |_, lock| continuo_core::v2::takeover::store::save_state(lock, &state).unwrap(),
    );
    assert_eq!(detect(), first);
    assert_eq!(lab.state().writeback_alerts, first.alerts);
    assert_eq!(lab.state().paused_targets.len(), 1);

    fs::write(&path, &clean).unwrap();
    let gone = detect();
    assert!(gone.alerts.is_empty() && gone.paused_targets.is_empty());
    let state = lab.state();
    assert!(state.writeback_alerts.is_empty() && state.paused_targets.is_empty());
    assert!(Status::load(&lab.env.paths).unwrap().paused.is_none());
}

/// A step is reached at most once, so a fault that fires says so.
#[test]
fn every_revert_step_is_reached() {
    let lab = Lab::new();
    let batch = lab.take_over();
    let seen: [Cell<u32>; 3] = Default::default();
    lab.revert(&batch, &[], |step| {
        if let Some(at) = STEPS.iter().position(|s| *s == step) {
            seen[at].set(seen[at].get() + 1);
        }
        false
    })
    .unwrap();
    assert_eq!(seen.each_ref().map(Cell::get), [1, 1, 1]);
}

/// Something that keeps a place from being written, and how it is undone.
struct Bent<'a> {
    place: PathBuf,
    why: &'a str,
    bend: Box<dyn Fn() + 'a>,
    mend: Box<dyn Fn() + 'a>,
}

fn run(program: &str, args: &[&str], at: &Path) {
    let mut command = std::process::Command::new(program);
    assert!(command.args(args).arg(at).status().unwrap().success());
}

impl Lab {
    /// A hard link, a directory nobody may write in and, on macOS, a locked file.
    fn bent(&self) -> Vec<Bent<'_>> {
        let env = &self.env;
        let (soul, other) = (env.hermes_home.join("SOUL.md"), env.home.join("other"));
        let (codex, rules) = (env.codex_home.clone(), self.claude_md());
        let bits = |at: &Path, mode| {
            fs::set_permissions(at, fs::Permissions::from_mode(mode)).unwrap();
        };
        let was = fs::metadata(&codex).unwrap().permissions().mode() & 0o777;
        let mut all = vec![
            Bent {
                place: soul.clone(),
                why: "硬链接",
                mend: Box::new({
                    let other = other.clone();
                    move || fs::remove_file(&other).unwrap()
                }),
                bend: Box::new(move || fs::hard_link(&soul, &other).unwrap()),
            },
            Bent {
                place: codex.clone(),
                why: "这个目录现在不能写",
                mend: Box::new({
                    let codex = codex.clone();
                    move || bits(&codex, was)
                }),
                bend: Box::new(move || bits(&codex, 0o555)),
            },
        ];
        if cfg!(target_os = "macos") {
            all.push(Bent {
                place: rules.clone(),
                why: "它被锁定了",
                mend: Box::new({
                    let rules = rules.clone();
                    move || run("/usr/bin/chflags", &["nouchg"], &rules)
                }),
                bend: Box::new(move || run("/usr/bin/chflags", &["uchg"], &rules)),
            });
        }
        all
    }
}

/// What cannot be written is listed before anybody confirms, with what helps. Mending it is one
/// way on; leaving it as it is gives everything else back.
#[test]
fn a_revert_names_what_it_cannot_write_and_goes_on_without_it() {
    let lab = Lab::new();
    let before = lab.machine();
    let batch = lab.take_over();
    let (taken, state) = (lab.machine(), lab.state());
    let bent = lab.bent();
    let ready = lab.preview(&batch, &[]).unwrap();
    assert!(ready.ready && ready.unwritable.is_empty());
    let lists = |preview: &RevertPreview, bent: &[&Bent]| {
        let mut places: Vec<_> = bent.iter().map(|b| (b.place.clone(), b.why)).collect();
        places.sort();
        let named = preview.unwritable.iter();
        for (u, (place, why)) in named.zip(&places) {
            assert_eq!(&u.path, place);
            assert!(u.reason.contains(why), "{u:?}");
        }
        assert_eq!(preview.unwritable.len(), places.len());
        let places: Vec<_> = places.into_iter().map(|(place, _)| place).collect();
        assert_eq!(preview.external_conflicts, places);
        places
    };
    for b in &bent {
        (b.bend)();
        let stopped = lab.preview(&batch, &[]).unwrap();
        assert!(!stopped.ready && stopped.binding.is_none() && stopped.plan.is_empty());
        lists(&stopped, &[b]);
        let asked = lab.with(
            |_| false,
            |t, _| t.authorize_revert(&app_confirm(ready.binding.as_ref().unwrap()), &stopped),
        );
        let e = asked.unwrap_err();
        assert_eq!(e.code, "blocked");
        for text in [&e.message, &stopped.summary.join("\n")] {
            assert!(text.contains(b.why), "{text}");
            assert!(text.contains(b.place.to_str().unwrap()), "{text}");
            assert!(!text.contains("改过"), "{text}");
        }
        (b.mend)();
        assert_eq!(lab.preview(&batch, &[]).unwrap(), ready);
    }
    assert_eq!((lab.machine(), lab.state()), (taken.clone(), state));

    bent.iter().for_each(|b| (b.bend)());
    let all: Vec<&Bent> = bent.iter().collect();
    let places = lists(&lab.preview(&batch, &[]).unwrap(), &all);
    let one = lab.preview(&batch, &places[..1]).unwrap();
    assert!(!one.ready, "the others are still open");
    let kept = lab.preview(&batch, &places).unwrap();
    assert!(kept.ready);
    lists(&kept, &all);
    let report = lab.revert(&batch, &places, |_| false).unwrap();
    assert_eq!(report.kept_paths, kept.kept);
    bent.iter().for_each(|b| (b.mend)());
    let after = lab.machine();
    let stays = |path: &Path| places.iter().any(|place| path.starts_with(place));
    for (path, node) in before.0.iter().chain(&taken.0) {
        let wanted = if stays(path) { &taken.0 } else { &before.0 };
        assert_eq!(after.0.get(path), wanted.get(path), "{path:?} {node:?}");
    }
    assert_eq!((&after.2, &after.3), (&before.2, &before.3));
    // What stays is still on record as Continuo's, so it can be taken over again.
    for (path, fragments) in &after.1 {
        let wanted = if stays(path) { &taken.1 } else { &before.1 };
        assert_eq!(wanted.get(path), Some(fragments), "{path:?}");
    }
    lab.closed(&batch);
    let again = lab.take_over();
    lab.revert(&again, &[], |_| false).unwrap();
    assert_eq!(lab.machine(), after);
}

/// A directory that is not there says nothing about what is in it: neither that somebody changed
/// it nor that it is back as it was. It is one place to put back, or to leave as it is with what
/// is on record there.
#[test]
fn a_revert_waits_for_a_directory_that_is_not_there() {
    let lab = Lab::new();
    let before = lab.machine();
    let batch = lab.take_over();
    let (taken, state) = (lab.machine(), lab.state());
    let ready = lab.preview(&batch, &[]).unwrap();
    let (here, away) = (lab.env.hermes_home.clone(), lab.env.home.join("away"));
    fs::rename(&here, &away).unwrap();
    let stopped = lab.preview(&batch, &[]).unwrap();
    assert!(!stopped.ready);
    assert_eq!(stopped.external_conflicts, [here.clone()]);
    assert_eq!(stopped.unwritable[0].path, here);
    let said = stopped.summary.join("\n");
    assert!(said.contains("这个目录现在不在") && !said.contains("改过"));
    let below = |all: &[PathBuf]| all.iter().any(|path| path.starts_with(&here));
    assert!(!below(&stopped.already_restored), "{stopped:?}");
    fs::rename(&away, &here).unwrap();
    assert_eq!(lab.preview(&batch, &[]).unwrap(), ready);
    assert_eq!((lab.machine(), lab.state()), (taken.clone(), state));

    fs::rename(&here, &away).unwrap();
    lab.revert(&batch, &[here.clone()], |_| false).unwrap();
    assert!(!here.exists());
    fs::rename(&away, &here).unwrap();
    let after = lab.machine();
    for path in before.0.keys().chain(taken.0.keys()) {
        let wanted = if path.starts_with(&here) {
            &taken
        } else {
            &before
        };
        assert_eq!(after.0.get(path), wanted.0.get(path), "{path:?}");
    }
    let its = |all: &continuo_core::v2::contract::Ownership| {
        all.keys().filter(|path| path.starts_with(&here)).count()
    };
    assert_eq!(its(&after.1), its(&taken.1), "still on record");
    lab.closed(&batch);
    let again = lab.take_over();
    lab.revert(&again, &[], |_| false).unwrap();
}

/// A name that comes after the preview: before anything is written, while it is written, and
/// when what was written has to go back. It is called what it is, not an edit by somebody.
#[test]
fn another_name_that_comes_during_a_revert_is_named() {
    let lab = Lab::new();
    let before = lab.machine();
    let batch = lab.take_over();
    let (taken, state) = (lab.machine(), lab.state());
    let path = lab.env.codex_home.join("AGENTS.md");
    let other = lab.env.home.join("other");
    let link = || fs::hard_link(&path, &other).unwrap();
    let says = |text: &str| {
        for word in ["AGENTS.md：", "硬链接", "另存一份，再放回原处"] {
            assert!(text.contains(word), "{word} in {text}");
        }
        assert!(!text.contains("外部改动"), "{text}");
    };

    let late = lab.with(
        |_| false,
        |t, lock| {
            let preview = t.preview_revert(&batch, &[])?;
            let caller = app_confirm(preview.binding.as_ref().unwrap());
            let proof = t.authorize_revert(&caller, &preview)?;
            link();
            t.revert(lock, &batch, &[], &proof)
        },
    );
    let e = late.unwrap_err();
    assert_eq!(e.code, "blocked", "{e}");
    says(&e.message);
    fs::remove_file(&other).unwrap();
    assert_eq!((lab.machine(), lab.state()), (taken.clone(), state.clone()));

    let e = lab
        .revert(&batch, &[], |step| {
            if step == "before_revert_apply" {
                link();
            }
            false
        })
        .unwrap_err();
    assert_eq!(e.code, "io_error", "{e}");
    says(&e.message);
    let details = e.details.unwrap();
    assert_eq!(details["rolled_back"], true, "{details}");
    assert_eq!(details["path"], "~/.codex/AGENTS.md");
    fs::remove_file(&other).unwrap();
    assert_eq!((lab.machine(), lab.state()), (taken, state));

    let e = lab
        .revert(&batch, &[], |step| {
            let last = step == "after_revert_apply";
            if last {
                link();
            }
            last
        })
        .unwrap_err();
    says(&e.message);
    assert_eq!(e.details.unwrap()["status"], "退回未完成");
    let mark = lab.state().revert_incomplete.unwrap();
    assert_eq!(mark.paths, [path.clone()]);
    says(&mark.reason);
    // The same way on: named, mended, finished.
    let stopped = lab.preview(&batch, &[]).unwrap();
    assert!(!stopped.ready);
    assert_eq!(stopped.unwritable[0].path, path);
    fs::remove_file(&other).unwrap();
    lab.revert(&batch, &[], |_| false).unwrap();
    assert_eq!(lab.machine(), before);
    lab.closed(&batch);
}

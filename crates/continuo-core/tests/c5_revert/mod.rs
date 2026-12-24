//! `local.takeover_revert` when it does not go through at once: a failure in the middle, a
//! process that dies, files changed since the takeover, and the retry that finishes it.
use super::*;
use continuo_core::v2::takeover::{RevertPreview, RevertReport};
use std::{cell::Cell, os::unix::process::ExitStatusExt, process::Command};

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

/// The directory a child process works in, the library there, what to do and where to die.
const CHILD: [&str; 5] = [
    "CONTINUO_C5_CHILD",
    "CONTINUO_C5_REPO",
    "CONTINUO_C5_COMMIT",
    "CONTINUO_C5_RUNS",
    "CONTINUO_C5_STEP",
];

/// Not a test of its own: the process [`Lab::killed`] starts.
#[test]
fn a_process_to_be_killed() {
    let [Some(root), Some(repo), Some(commit), Some(runs), Some(step)] =
        CHILD.map(|name| std::env::var(name).ok())
    else {
        return;
    };
    let mut env = ThreeAgentEnv::at(Path::new(&root));
    (env.repo_id, env.commit) = (repo, commit);
    let lab = Lab::of(env);
    match runs.as_str() {
        "takeover" => super::c5_skills::die_while_taking_over(lab, &step),
        batch => drop(lab.revert(batch, &[], |s| s == step && die()).unwrap()),
    }
    std::process::exit(0);
}

/// Ends this process like a power cut: nothing is closed, unlocked or cleaned up by it.
pub(super) fn die() -> bool {
    // SAFETY: raise has no preconditions, and nothing runs after SIGKILL.
    unsafe { libc::raise(libc::SIGKILL) };
    unreachable!()
}

impl Lab {
    pub fn new() -> Self {
        Self::of(ThreeAgentEnv::new())
    }

    /// Runs a `takeover`, or the revert of a batch, on this machine in a process of its own that
    /// is killed at `step`. Whether it came that far.
    pub fn killed(&self, runs: &str, step: &str) -> bool {
        let env = &self.env;
        let root = env.home.parent().unwrap().to_str().unwrap();
        let values = [root, &env.repo_id, &env.commit, runs, step];
        let out = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "--nocapture"])
            .arg("c5_revert::a_process_to_be_killed")
            .env("HOME", &env.home)
            .envs(CHILD.into_iter().zip(values))
            .output()
            .unwrap();
        match (out.status.code(), out.status.signal()) {
            (None, Some(libc::SIGKILL)) => true,
            (Some(0), None) => false,
            _ => panic!("{runs} {step}: {out:?}"),
        }
    }

    fn of(env: ThreeAgentEnv) -> Self {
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
        assert!(lab.killed(&batch, step), "{step}");
        assert!(lab.state().pending.is_some(), "{step}");
        // On record before the first file is written.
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

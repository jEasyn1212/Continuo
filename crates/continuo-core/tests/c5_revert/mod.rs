//! `local.takeover_revert` when it does not go through at once: a failure in the middle, a
//! process that dies, files changed since the takeover, and the retry that finishes it.
use super::*;
use continuo_core::v2::{
    takeover::{store, BatchRecord, RevertIncomplete, RevertPreview, RevertReport},
    writer::SwitchReceipt,
};
use std::{
    cell::Cell,
    os::unix::process::ExitStatusExt,
    panic::{catch_unwind, AssertUnwindSafe},
    process::Command,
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
    /// Changed files the person wants back as they were before the takeover.
    pub restore: BTreeSet<PathBuf>,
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
            restore: BTreeSet::new(),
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
        hooks.restore = self.restore.clone();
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
        // Asked once more, it says that this is done, not that the batch is the wrong one.
        let again = self.preview(batch, &[]).unwrap_err();
        assert_eq!(again.details.unwrap()["reason"], "reverted");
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

/// `restore` gives the earlier content of a changed file back, and only of one the preview says
/// it can. What the file held is in the backup the report names, a further edit after the
/// preview is never overwritten, and an attempt that fails or dies leaves the edit in place.
#[test]
fn a_changed_file_goes_back_when_the_person_says_so() {
    let mut lab = Lab::new();
    let batch = lab.take_over();
    lab.incomplete(&batch);
    let stopped = lab.machine();
    let edited = lab.claude_md();
    let codex = lab.env.codex_home.join("AGENTS.md");
    let open = lab.preview(&batch, &[]).unwrap();
    assert_eq!(open.restorable, [edited.clone()]);
    assert!(open.replaced.is_empty() && !open.ready);

    // Nothing else may be named, nor one file in both lists.
    for (restore, keep) in [
        (vec![codex.clone()], vec![]),
        (vec![edited.clone(), lab.env.codex_home.clone()], vec![]),
        (vec![edited.clone()], vec![edited.clone()]),
    ] {
        lab.restore = restore.into_iter().collect();
        let err = lab.preview(&batch, &keep).unwrap_err();
        assert!(Code::InvalidParams.is(&err), "{err}");
        let allowed = &err.details.unwrap()["allowed"];
        assert_eq!(*allowed, serde_json::json!([edited]));
    }

    lab.restore = [edited.clone()].into();
    let ready = lab.preview(&batch, &[]).unwrap();
    assert!(ready.ready && ready.kept.is_empty());
    assert_eq!(ready.replaced, [edited.clone()]);
    assert!(ready.restore_paths.contains(&edited));
    let name = edited.to_str().unwrap();
    assert!(ready.summary.iter().any(|l| l.ends_with(name)));
    // Keeping it is another plan.
    let restore = std::mem::take(&mut lab.restore);
    let kept = lab.preview(&batch, std::slice::from_ref(&edited)).unwrap();
    assert_ne!(kept.plan, ready.plan);
    lab.restore = restore;

    // Edited once more after the preview: refused, and that edit stays.
    fs::write(&edited, "Edited again.\n").unwrap();
    let stale = lab.with(
        |_| false,
        |t, lock| {
            let proof = t
                .authorize_revert(&app_confirm(ready.binding.as_ref().unwrap()), &ready)
                .unwrap();
            t.revert(lock, &batch, &[], &proof).unwrap_err()
        },
    );
    assert!(Code::ConfirmationStale.is(&stale), "{stale}");
    assert_eq!(fs::read_to_string(&edited).unwrap(), "Edited again.\n");
    fs::write(&edited, EDIT).unwrap();

    for step in STEPS {
        let err = lab.revert(&batch, &[], |s| s == step).unwrap_err();
        assert_eq!(err.details.as_ref().unwrap()["rolled_back"], true, "{step}");
        assert_eq!(lab.machine(), stopped, "{step}");
    }
}

/// Dead at the first, middle and last writes of a revert that gives a changed file its earlier
/// content back: what the file held is there again to be asked about, or the revert is
/// finished whole.
#[test]
fn a_file_that_was_going_back_is_asked_about_again() {
    let mut lab = Lab::new();
    let before = lab.machine();
    let batch = lab.take_over();
    let edited = lab.claude_md();
    fs::write(&edited, EDIT).unwrap();
    lab.restore = [edited.clone()].into();
    let start = lab.machine();
    let saved = Saved::of(&lab);
    let held = |lab: &Lab, report: &RevertReport| {
        let [one] = &report.replaced[..] else {
            panic!("{:?}", report.replaced)
        };
        assert_eq!(one.path, edited);
        assert!(one.backup.as_ref().unwrap().is_file());
        let id = report.receipt_id.as_ref().unwrap();
        match lab.writer.backed_up(id, &edited).unwrap() {
            Some(NodeState::File { content, .. }) => assert_eq!(content, EDIT.as_bytes()),
            other => panic!("{}", other.is_some()),
        }
        assert!(report.kept_paths.is_empty());
        assert_eq!(lab.machine(), before);
        lab.closed(&batch);
    };
    const MANY: usize = 10_000;
    dying(&mut lab, MANY);
    held(&lab, &lab.revert(&batch, &[], |_| false).unwrap());
    let writes = MANY - LEFT.get();
    let mut undone = 0;
    for at in [1, writes / 2, writes - 1, writes] {
        saved.put_back(&mut lab);
        dying(&mut lab, at);
        let run = AssertUnwindSafe(|| lab.revert(&batch, &[], |_| false).unwrap());
        assert!(catch_unwind(run).is_err(), "{at} of {writes}");
        lab.writer = lab.env.writer();
        let halfway = lab.with(|_| false, |t, _| t.writer.unfinished(t.guard).unwrap());
        if halfway.unwrap().complete {
            assert_eq!(at, writes);
            let done = lab.with(|_| false, |t, lock| t.recover(lock)).unwrap();
            assert!(matches!(done, Some(RecoveryOutcome::Completed { .. })));
            assert_eq!(lab.machine(), before);
            lab.closed(&batch);
            continue;
        }
        undone += usize::from(fs::read_to_string(&edited).unwrap() != EDIT);
        let restore = std::mem::take(&mut lab.restore);
        let open = lab.preview(&batch, &[]).unwrap();
        lab.restore = restore;
        assert_eq!(open.external_conflicts, [edited.clone()], "{at}");
        assert_eq!(open.restorable, [edited.clone()], "{at}");
        assert!(!open.already_restored.contains(&edited), "{at}");
        assert!(!open.taken_back.is_empty(), "{at}");
        held(&lab, &lab.revert(&batch, &[], |_| false).unwrap());
    }
    assert!(undone > 0, "the file was already replaced when it stopped");
    // Taken back by a sync instead: the edit is there again.
    saved.put_back(&mut lab);
    dying(&mut lab, writes - 1);
    let run = AssertUnwindSafe(|| lab.revert(&batch, &[], |_| false).unwrap());
    assert!(catch_unwind(run).is_err());
    lab.writer = lab.env.writer();
    lab.with(|_| false, |t, lock| t.recover(lock)).unwrap();
    assert_eq!(lab.machine(), start);
}

/// A file somebody removed can be had back; a directory in its place, or one whose folder is
/// gone too, can only be left.
#[test]
fn only_a_file_in_its_folder_is_offered_back() {
    let mut lab = Lab::new();
    let before = lab.machine();
    let batch = lab.take_over();
    let edited = lab.claude_md();
    fs::remove_file(&edited).unwrap();
    fs::create_dir(&edited).unwrap();
    let preview = lab.preview(&batch, &[]).unwrap();
    assert_eq!(preview.external_conflicts, [edited.clone()]);
    assert!(preview.restorable.is_empty());
    fs::remove_dir(&edited).unwrap();
    assert_eq!(
        lab.preview(&batch, &[]).unwrap().restorable,
        [edited.clone()]
    );
    lab.restore = [edited.clone()].into();
    let report = lab.revert(&batch, &[], |_| false).unwrap();
    assert_eq!(report.replaced.len(), 1);
    assert_eq!(report.replaced[0].backup, None);
    assert_eq!(lab.machine(), before);
    lab.closed(&batch);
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

thread_local!(static LEFT: Cell<usize> = const { Cell::new(0) });

/// The machine of a lab as it was, to start every case from without building it again.
struct Saved {
    copy: tempfile::TempDir,
    entries: Vec<LegacyEntry>,
}

impl Saved {
    fn of(lab: &Lab) -> Self {
        let copy = tempfile::tempdir().unwrap();
        Self::copied(lab, &lab.env.home, &copy.path().join("home"));
        let entries = lab.legacy.entries.borrow().clone();
        Self { copy, entries }
    }

    fn put_back(&self, lab: &mut Lab) {
        Self::opened(&lab.env.home, lab);
        fs::remove_dir_all(&lab.env.home).unwrap();
        Self::copied(lab, &self.copy.path().join("home"), &lab.env.home);
        *lab.legacy.entries.borrow_mut() = self.entries.clone();
        lab.writer = lab.env.writer();
    }

    /// Hermes' memory is unreadable in the lab: `home` with it readable, and how to close it.
    fn opened(home: &Path, lab: &Lab) -> [(PathBuf, fs::Permissions); 2] {
        let file = lab.env.hermes_memory_file.strip_prefix(&lab.env.home);
        let file = home.join(file.unwrap());
        let dir = file.parent().unwrap().to_owned();
        let open = |path: PathBuf, mode| {
            let was = fs::metadata(&path).unwrap().permissions();
            fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
            (path, was)
        };
        let dir = open(dir, 0o755);
        [open(file, 0o644), dir]
    }

    fn copied(lab: &Lab, from: &Path, to: &Path) {
        let closed = Self::opened(from, lab);
        let done = std::process::Command::new("cp")
            .arg("-Rp")
            .args([from, to])
            .status();
        assert!(done.unwrap().success());
        for (path, mode) in closed {
            let copy = to.join(path.strip_prefix(from).unwrap());
            fs::set_permissions(copy, mode.clone()).unwrap();
            fs::set_permissions(path, mode).unwrap();
        }
    }
}

/// The process dies once the `at`-th change of the agents' files is on disk.
fn dying(lab: &mut Lab, at: usize) {
    LEFT.set(at);
    lab.writer = lab.env.writer().with_fault(|phase, step| {
        if (phase, step) == ("node", "readback") && LEFT.get() > 0 {
            LEFT.set(LEFT.get() - 1);
            assert_ne!(LEFT.get(), 0, "the process dies here");
        }
        false
    });
}

/// Dead after each single write of a revert or a takeover, with and without a file somebody
/// changes before Continuo runs again. Without, recovery does it alone; so it does when it had
/// not come to the changed file, which stays as it is. With, the preview lists what is back, what
/// is not and what was changed, and the revert goes on once the person said what stays and what
/// goes back; no file of `state/` has to be touched by hand.
fn stopped_halfway(taking: bool) {
    let (mut blocked, mut alone) = (0, 0);
    let mut lab = Lab::new();
    let before = lab.machine();
    let batch = (!taking).then(|| lab.take_over());
    let start = lab.machine();
    let saved = Saved::of(&lab);
    for at in 1.. {
        let mut ended = false;
        for edit in [false, true] {
            saved.put_back(&mut lab);
            dying(&mut lab, at);
            let run = AssertUnwindSafe(|| match &batch {
                Some(batch) => drop(lab.revert(batch, &[], |_| false).unwrap()),
                None => drop(lab.take_over()),
            });
            ended = catch_unwind(run).is_ok();
            lab.writer = lab.env.writer();
            if ended {
                break;
            }
            if !edit {
                lab.with(|_| false, |t, lock| t.recover(lock)).unwrap();
                let now = lab.machine();
                // Everything was written: a takeover is live then, and given back like any other.
                if taking && lab.state().active_batch.is_some() {
                    let batch = lab.state().active_batch.unwrap();
                    lab.revert(&batch, &[], |_| false).unwrap();
                    assert_eq!(lab.machine(), before, "{at}");
                    continue;
                }
                assert!(now == before || now == start, "{at}");
                assert!(lab.state().pending.is_none() && lab.state().revert_incomplete.is_none());
                continue;
            }
            let case = format!("taking over {taking}, write {at}");
            let batch = lab.state().pending.unwrap().batch_id;
            let edited = match at % 2 {
                0 => lab.claude_md(),
                _ => lab.env.codex_home.join("AGENTS.md"),
            };
            fs::write(&edited, EDIT).unwrap();
            lab.restore.clear();
            let halfway = lab.machine();
            let (state, unfinished) = lab.with(
                |_| false,
                |t, _| (t.state().unwrap(), t.writer.unfinished(t.guard).unwrap()),
            );

            let preview = lab.preview(&batch, &[]).unwrap();
            let waits = unfinished.is_some_and(|u| !u.unknown.is_empty());
            if waits {
                blocked += 1;
                assert_eq!(preview.external_conflicts, [edited.clone()], "{case}");
                assert!(!preview.ready, "{case}");
                let stopped = lab.with(|_| false, |t, _| t.stopped()).unwrap().unwrap();
                assert_eq!(
                    (stopped.batch_id, stopped.paths),
                    (batch.clone(), vec![edited.clone()])
                );
            }
            assert_eq!(lab.machine(), halfway, "{case}: looking changes nothing");
            assert_eq!(lab.state(), state, "{case}: looking changes nothing");

            let settled = (at % 3 == 0).then(|| lab.with(|_| false, |t, lock| t.recover(lock)));
            // A sync that runs in between puts everything else back when it had not come to that
            // file. Otherwise it marks the batch and touches no file.
            if let Some(settled) = settled.as_ref().filter(|_| !waits) {
                alone += 1;
                let undone = matches!(settled, Ok(Some(RecoveryOutcome::RolledBack { .. })));
                assert!(undone, "{case}: {settled:?}");
                assert_eq!(fs::read_to_string(&edited).unwrap(), EDIT, "{case}");
                let mut now = lab.machine();
                now.0.insert(edited.clone(), start.0[&edited].clone());
                assert_eq!(now, start, "{case}");
                let state = lab.state();
                assert!(state.pending.is_none() && state.revert_incomplete.is_none());
                if taking {
                    let e = lab.preview(&batch, &[]).unwrap_err();
                    assert_eq!(e.details.unwrap()["reason"], "rolled_back", "{case}");
                    continue;
                }
            } else if let Some(settled) = settled {
                let e = settled.unwrap_err();
                assert!(Code::JournalPending.is(&e), "{case}: {e}");
                let details = e.details.clone().unwrap();
                assert_eq!(details["next"], "local.takeover_revert", "{case}");
                let status = ["退回未完成", "接管未完成"][usize::from(taking)];
                assert_eq!(details["status"], status, "{case}");
                assert_eq!(lab.machine().0, halfway.0, "{case}");
                assert_eq!(lab.state().revert_incomplete.unwrap().batch_id, batch);
            }
            let goes_back = at % 4 < 2;
            let keep = match goes_back {
                true => &[][..],
                false => std::slice::from_ref(&edited),
            };
            if goes_back {
                lab.restore.insert(edited.clone());
            }
            let done = lab.revert(&batch, keep, |_| false);
            let done = done.unwrap_or_else(|e| panic!("{case}: {e} {:?}", e.details));
            assert_eq!(done.kept_paths, keep, "{case}");
            assert_eq!(done.replaced.len(), usize::from(goes_back), "{case}");
            let mut now = lab.machine();
            if !goes_back {
                assert_eq!(fs::read_to_string(&edited).unwrap(), EDIT, "{case}");
                now.0.insert(edited.clone(), before.0[&edited].clone());
            }
            lab.restore.clear();
            assert_eq!(now, before, "{case}");
            lab.closed(&batch);
        }
        if ended {
            break;
        }
    }
    assert!(blocked > 5 && alone > 0, "{blocked} {alone}");
}

#[test]
fn a_revert_stopped_after_any_write_goes_on() {
    stopped_halfway(false);
}

#[test]
fn a_takeover_stopped_after_any_write_can_be_given_back() {
    stopped_halfway(true);
}

thread_local!(static SEEN: Cell<(usize, usize)> = const { Cell::new((0, 0)) });

/// The process dies at the `at`-th place where the writer's own files differ from the place
/// before; without `at`, the places are counted: all of them, and up to the last agent's file.
fn cut(lab: &mut Lab, at: Option<usize>) {
    LEFT.set(at.unwrap_or(0));
    SEEN.set((0, 0));
    lab.writer = lab.env.writer().with_fault(|phase, step| {
        // Before the receipt of the switch, only the record of the takeover itself is new.
        let differs = ["rename", "remove", "mkdir"].contains(&step) || step == "receipt";
        if !differs {
            return false;
        }
        let (all, files) = SEEN.get();
        SEEN.set((all + 1, if phase == "node" { all + 1 } else { files }));
        assert_ne!(all + 1, LEFT.get(), "the process dies here");
        false
    });
}

/// Dead at each place between the last file and the record of the batch. Whatever is on disk by
/// then, a takeover is in force afterwards: it is given back as a whole, and an old tool that
/// writes again is noticed. A revert is through. Once the switch has its receipt, a file somebody
/// changes in between is an edit, not a reason to forget what was done.
fn stopped_at_the_end(taking: bool) {
    let mut lab = Lab::new();
    let before = lab.machine();
    let batch = (!taking).then(|| lab.take_over());
    let saved = Saved::of(&lab);
    let run = |lab: &Lab| match &batch {
        Some(batch) => drop(lab.revert(batch, &[], |_| false).unwrap()),
        None => drop(lab.take_over()),
    };
    cut(&mut lab, None);
    run(&lab);
    let ((all, files), mut closed) = (SEEN.get(), 0);
    assert!(all > files && files > 0, "{all} {files}");
    for (at, edit) in (files + 1..=all).flat_map(|at| [(at, false), (at, true)]) {
        if edit && closed == 0 {
            // `stopped_halfway` has these.
            continue;
        }
        let case = format!("taking over {taking}, {at} of {files} to {all}, edited {edit}");
        saved.put_back(&mut lab);
        cut(&mut lab, Some(at));
        assert!(catch_unwind(AssertUnwindSafe(|| run(&lab))).is_err());
        lab.writer = lab.env.writer();
        let journal = lab.state().pending.expect(&case);
        let receipts = lab.writer.switch_receipts().unwrap();
        let its = |r: &SwitchReceipt| Some(&r.switch.id) == journal.switch_id.as_ref();
        closed += usize::from(!edit && receipts.iter().any(its));
        let edited = lab.claude_md();
        if edit {
            fs::write(&edited, EDIT).unwrap();
        }
        let done = lab.with(|_| false, |t, lock| t.recover(lock));
        assert!(
            matches!(done, Ok(Some(RecoveryOutcome::Completed { .. }))),
            "{case}: {done:?}"
        );
        let batch = journal.batch_id;
        assert!(lab.writer.switch_pending().unwrap().is_none(), "{case}");
        if taking {
            let state = lab.state();
            assert_eq!(state.active_batch.as_ref(), Some(&batch), "{case}");
            assert_eq!(state.batch(&batch).unwrap().status, BatchStatus::Active);
            assert!(state.pending.is_none() && state.writer_switched && !state.background_paused);
            let now = fs::read(&edited).unwrap();
            let marked = format!("{MY_HUB_START}\nold\n{MY_HUB_END}\n");
            fs::write(&edited, [&now[..], marked.as_bytes()].concat()).unwrap();
            let seen = lab.with(|_| false, |t, _| t.writeback().unwrap());
            assert_eq!(seen.paused_targets, ["claude-work"], "{case}");
            fs::write(&edited, now).unwrap();
            let keep = match edit {
                true => std::slice::from_ref(&edited),
                false => &[],
            };
            let conflicts = lab.preview(&batch, &[]).unwrap().external_conflicts;
            assert_eq!(conflicts, keep, "{case}");
            lab.revert(&batch, keep, |_| false).unwrap();
        }
        let mut now = lab.machine();
        if edit {
            assert_eq!(fs::read_to_string(&edited).unwrap(), EDIT, "{case}");
            now.0.insert(edited.clone(), before.0[&edited].clone());
        }
        assert_eq!(now, before, "{case}");
        lab.closed(&batch);
    }
    assert!(closed > 1, "{closed}");
}

#[test]
fn a_takeover_stopped_before_its_batch_is_on_record_is_in_force() {
    stopped_at_the_end(true);
}

#[test]
fn a_revert_stopped_before_it_is_on_record_is_through() {
    stopped_at_the_end(false);
}

/// Dead halfway, a file it had not come to changed, and dead again while the rest goes back. What
/// is to stay as somebody made it is known all the same: nobody is asked, nothing is marked.
fn stopped_twice(taking: bool) {
    let mut lab = Lab::new();
    let batch = (!taking).then(|| lab.take_over());
    let start = lab.machine();
    let saved = Saved::of(&lab);
    let files = [lab.claude_md(), lab.env.codex_home.join("AGENTS.md")];
    let halfway = |lab: &mut Lab, edited: &Path| {
        saved.put_back(lab);
        dying(lab, 3);
        let run = AssertUnwindSafe(|| match &batch {
            Some(batch) => drop(lab.revert(batch, &[], |_| false).unwrap()),
            None => drop(lab.take_over()),
        });
        assert!(catch_unwind(run).is_err());
        fs::write(edited, EDIT).unwrap();
        lab.writer = lab.env.writer();
        let left = lab.with(|_| false, |t, _| t.writer.unfinished(t.guard).unwrap());
        left.is_some_and(|u| u.unknown.is_empty())
    };
    let recover = |lab: &Lab| lab.with(|_| false, |t, lock| t.recover(lock));
    let mut alone = files.iter().filter(|file| halfway(&mut lab, file));
    let edited = alone.next().expect("a file it had not come to").clone();
    assert!(halfway(&mut lab, &edited));
    cut(&mut lab, None);
    recover(&lab).unwrap();
    let all = SEEN.get().0;
    assert!(all > 3, "{all}");
    for at in 1..=all {
        let case = format!("taking over {taking}, {at} of {all}");
        assert!(halfway(&mut lab, &edited));
        cut(&mut lab, Some(at));
        assert!(catch_unwind(AssertUnwindSafe(|| recover(&lab))).is_err());
        lab.writer = lab.env.writer();
        let done = recover(&lab);
        assert!(
            matches!(done, Ok(None | Some(RecoveryOutcome::RolledBack { .. }))),
            "{case}: {done:?}"
        );
        let state = lab.state();
        assert!(state.pending.is_none() && state.revert_incomplete.is_none());
        assert!(lab.writer.switch_pending().unwrap().is_none(), "{case}");
        assert_eq!(state.active_batch.is_some(), !taking, "{case}");
        assert_eq!(fs::read_to_string(&edited).unwrap(), EDIT, "{case}");
        let mut now = lab.machine();
        now.0.insert(edited.clone(), start.0[&edited].clone());
        assert_eq!(now, start, "{case}");
    }
}

#[test]
fn a_takeover_stopped_twice_leaves_what_was_changed() {
    stopped_twice(true);
}

#[test]
fn a_revert_stopped_twice_leaves_what_was_changed() {
    stopped_twice(false);
}

/// A takeover or a revert that fails with everything written, and so puts it all back.
fn failing(lab: &Lab, batch: Option<&String>) {
    let failed = match batch {
        Some(batch) => lab
            .revert(batch, &[], |s| s == "after_revert_checkout")
            .unwrap_err(),
        None => lab.with(
            |s| s == "after_checkout",
            |t, lock| {
                let preview = t.preview().unwrap();
                let shown = app_confirm(preview.binding.as_ref().unwrap());
                let proof = t.authorize_takeover(&shown, &preview).unwrap();
                t.execute(lock, &preview.plan, &proof).unwrap_err()
            },
        ),
    };
    assert_eq!(failed.details.unwrap()["rolled_back"], true);
}

/// What the switch of the unfinished attempt says became of it.
fn told(lab: &Lab) -> Option<SwitchOutcome> {
    let id = lab.state().pending.unwrap().switch_id.unwrap();
    let receipts = lab.writer.switch_receipts().unwrap();
    let its = receipts.into_iter().find(|r| r.switch.id == id);
    its.map(|r| r.outcome)
}

/// Failed, and dead at each place between the last file that went back and the record of it.
/// Nobody else touched a file, so nobody is asked anything: all is as before the attempt, and
/// the next one goes through. A file somebody changed is the only one that is named, and only
/// until the switch has its receipt.
fn stopped_while_going_back(taking: bool) {
    let mut lab = Lab::new();
    let before = lab.machine();
    let batch = (!taking).then(|| lab.take_over());
    let start = lab.machine();
    let saved = Saved::of(&lab);
    cut(&mut lab, None);
    failing(&lab, batch.as_ref());
    let ((all, files), mut seen) = (SEEN.get(), BTreeSet::new());
    assert!(all > files && files > 0, "{all} {files}");
    // In the middle the writer notes one file after the other and nothing else differs: some of
    // these places stand for all of them.
    let ends = |at: usize| at <= files + 2 || at + 6 > all;
    let places = (files + 1..=all).filter(|at| ends(*at) || at % 8 == 0);
    for (at, edit) in places.flat_map(|at| [(at, false), (at, true)]) {
        if edit && !ends(at) {
            continue;
        }
        saved.put_back(&mut lab);
        cut(&mut lab, Some(at));
        let run = AssertUnwindSafe(|| failing(&lab, batch.as_ref()));
        assert!(catch_unwind(run).is_err());
        lab.writer = lab.env.writer();
        let told = told(&lab);
        let case = format!("taking over {taking}, {at} of {files} to {all}, {edit}, {told:?}");
        assert_ne!(told, Some(SwitchOutcome::Completed), "{case}");
        let left = lab.writer.switch_pending().unwrap().is_some();
        seen.insert((told.is_some(), left));
        let batch = lab.state().pending.unwrap().batch_id;
        let edited = lab.claude_md();
        if edit {
            fs::write(&edited, EDIT).unwrap();
        }
        // The last write is not on record either yet: [`stopped_halfway`] has these.
        let open = lab.with(|_| false, |t, _| t.writer.unfinished(t.guard).unwrap());
        let open = open.is_some_and(|u| !u.unknown.is_empty());
        let done = lab.with(|_| false, |t, lock| t.recover(lock));
        if edit && told.is_none() {
            let e = done.unwrap_err();
            let code = [Code::ExternalChange, Code::JournalPending][usize::from(open)];
            assert!(code.is(&e), "{case}: {e}");
            let mark = lab.state().revert_incomplete.expect(&case);
            assert_eq!(mark.paths, [edited.clone()], "{case}");
        } else {
            assert!(
                matches!(done, Ok(Some(RecoveryOutcome::RolledBack { .. }))),
                "{case}: {done:?}"
            );
            assert!(lab.writer.switch_pending().unwrap().is_none(), "{case}");
            let state = lab.state();
            assert!(state.pending.is_none() && state.revert_incomplete.is_none());
            assert!(!state.background_paused, "{case}");
            assert_eq!(state.active_batch.is_some(), !taking, "{case}");
            assert_eq!(state.legacy_paused, !taking, "{case}");
            let mut now = lab.machine();
            if edit {
                assert_eq!(fs::read_to_string(&edited).unwrap(), EDIT, "{case}");
                now.0.insert(edited.clone(), start.0[&edited].clone());
            }
            assert_eq!(now, start, "{case}");
        }
        let marked = lab.state().revert_incomplete.is_some();
        let batch = match taking && !marked {
            true => lab.take_over(),
            false => batch,
        };
        // A takeover of the edited file has the edit as what was there before.
        let keep = match edit && (marked || !taking) {
            true => std::slice::from_ref(&edited),
            false => &[],
        };
        let conflicts = lab.preview(&batch, &[]).unwrap().external_conflicts;
        assert_eq!(conflicts, keep, "{case}");
        let done = lab.revert(&batch, keep, |_| false);
        done.unwrap_or_else(|e| panic!("{case}: {e} {:?}", e.details));
        let mut now = lab.machine();
        if edit {
            assert_eq!(fs::read_to_string(&edited).unwrap(), EDIT, "{case}");
            now.0.insert(edited.clone(), before.0[&edited].clone());
        }
        assert_eq!(now, before, "{case}");
        lab.closed(&batch);
    }
    // Without a receipt of the switch, with one next to its journal, and with one alone.
    assert_eq!(seen, [(false, true), (true, true), (true, false)].into());
}

#[test]
fn a_failed_takeover_stopped_while_going_back_is_undone() {
    stopped_while_going_back(true);
}

#[test]
fn a_failed_revert_stopped_while_going_back_leaves_the_takeover_in_force() {
    stopped_while_going_back(false);
}

/// Bring `lab` to where a failed attempt has its receipt, "rolled back", and its journal is not
/// cleared yet.
fn rolled_back_but_open(lab: &mut Lab, batch: Option<&String>) {
    let saved = Saved::of(lab);
    cut(lab, None);
    failing(lab, batch);
    let (all, files) = SEEN.get();
    for at in (files + 1..=all).rev() {
        saved.put_back(lab);
        cut(lab, Some(at));
        let run = AssertUnwindSafe(|| failing(lab, batch));
        assert!(catch_unwind(run).is_err());
        lab.writer = lab.env.writer();
        if told(lab).is_some() && lab.writer.switch_pending().unwrap().is_some() {
            return;
        }
    }
    panic!("never stopped between the receipt and the journal");
}

/// The batch is marked while the journal of a failed attempt says "rolled back": giving it back
/// closes that journal as its receipt has it, whatever step of that the process dies at.
#[test]
fn a_batch_marked_with_a_closed_attempt_is_given_back() {
    for taking in [true, false] {
        let mut lab = Lab::new();
        let before = lab.machine();
        let batch = (!taking).then(|| lab.take_over());
        rolled_back_but_open(&mut lab, batch.as_ref());
        // As an earlier version recovered it.
        let mut state = lab.state();
        let journal = state.pending.take().unwrap();
        let batch = journal.batch_id;
        state.revert_incomplete = Some(RevertIncomplete {
            batch_id: batch.clone(),
            label: "退回未完成".into(),
            reason: "an interrupted revert met externally modified files".into(),
            paths: vec![],
            recorded_at: NOW,
        });
        (state.background_paused, state.legacy_paused) = (true, true);
        if taking {
            let backup = store::load_backup(&lab.env.paths, &batch).unwrap().unwrap();
            let targets = backup.nodes.iter().flat_map(|n| n.targets.clone());
            let targets: BTreeSet<String> = targets.collect();
            state.batches.push(BatchRecord {
                batch_id: batch.clone(),
                layout: backup.layout,
                commit: backup.commit,
                targets: targets.into_iter().collect(),
                status: BatchStatus::RevertIncomplete,
                created_at: backup.created_at,
                updated_at: NOW,
                receipt_id: backup.receipt_id,
                switch_id: backup.switch_id,
                backup_path: store::backup_file(&lab.env.paths, &batch).unwrap(),
            });
        } else {
            state.batches[0].status = BatchStatus::RevertIncomplete;
        }
        store::save_state(&lab.env.lock(), &state).unwrap();
        let saved = Saved::of(&lab);
        // Not at all, with the old journal still there, and with it just cleared.
        for at in 0..=2 {
            let case = format!("taking over {taking}, dead at {at}");
            saved.put_back(&mut lab);
            if at > 0 {
                cut(&mut lab, Some(at));
                let run = AssertUnwindSafe(|| lab.revert(&batch, &[], |_| false).map(drop));
                assert!(catch_unwind(run).is_err(), "{case}");
                lab.writer = lab.env.writer();
                let done = lab.with(|_| false, |t, lock| t.recover(lock));
                let done = done.unwrap_or_else(|e| panic!("{case}: {e}"));
                assert!(lab.writer.switch_pending().unwrap().is_none(), "{case}");
                if matches!(done, Some(RecoveryOutcome::Completed { .. })) {
                    assert_eq!(lab.machine(), before, "{case}");
                    lab.closed(&batch);
                    continue;
                }
            }
            let done = lab.revert(&batch, &[], |_| false);
            done.unwrap_or_else(|e| panic!("{case}: {e} {:?}", e.details));
            assert_eq!(lab.machine(), before, "{case}");
            lab.closed(&batch);
        }
    }
}

/// Only the receipt of the attempt itself is read to finish it: another one that is damaged is
/// in nobody's way. Its own is named, nothing changes until it is whole again, and then the
/// takeover is in force.
#[test]
fn only_a_damaged_receipt_of_its_own_stops_the_recovery() {
    let mut lab = Lab::new();
    let saved = Saved::of(&lab);
    cut(&mut lab, None);
    lab.take_over();
    let (all, _) = SEEN.get();
    saved.put_back(&mut lab);
    cut(&mut lab, Some(all));
    assert!(catch_unwind(AssertUnwindSafe(|| lab.take_over())).is_err());
    lab.writer = lab.env.writer();
    assert_eq!(told(&lab), Some(SwitchOutcome::Completed));
    let journal = lab.state().pending.unwrap();
    let name = |id: &str| format!("switch-receipt-{id}.json");
    let dir = lab.env.paths.writer_state();
    fs::write(dir.join(name(&uuid::Uuid::new_v4().to_string())), "{").unwrap();
    let own = name(&journal.switch_id.unwrap());
    let whole = fs::read(dir.join(&own)).unwrap();
    fs::write(dir.join(&own), &whole[..whole.len() / 2]).unwrap();
    let was = (lab.machine(), lab.state());
    let e = lab.with(|_| false, |t, lock| t.recover(lock)).unwrap_err();
    assert!(e.message.contains(&own), "{e}");
    assert!(e.message.contains("切换回执"), "{e}");
    assert_eq!((lab.machine(), lab.state()), was);
    fs::write(dir.join(&own), whole).unwrap();
    lab.with(|_| false, |t, lock| t.recover(lock)).unwrap();
    assert_eq!(lab.state().active_batch, Some(journal.batch_id));
}

/// The journal of a switch that is not the one of the interrupted takeover is not closed for it.
#[test]
fn the_journal_of_another_switch_is_left_alone() {
    let mut lab = Lab::new();
    let before = lab.machine();
    // The takeover is on record, its switch begins next.
    lab.writer = lab.env.writer().with_fault(|phase, step| {
        assert_ne!((phase, step), ("switch", "begin"), "the process dies here");
        false
    });
    assert!(catch_unwind(AssertUnwindSafe(|| lab.take_over())).is_err());
    lab.writer = lab.env.writer();
    assert!(lab.state().pending.is_some());
    let other: continuo_core::v2::writer::Switch = serde_json::from_value(serde_json::json!({
        "id": uuid::Uuid::new_v4().to_string(), "kind": "round", "plan": "",
        "worktree": lab.env.worktree, "from": null, "to": null, "changeset": "",
        "receipts_before": 0, "nodes": [], "links": [], "held": [],
        "ledger": {"path": Ledger::path(&lab.env.paths), "before": null, "after": null},
    }))
    .unwrap();
    lab.writer.begin_switch(&lab.env.lock(), &other).unwrap();
    let done = lab.with(|_| false, |t, lock| t.recover(lock)).unwrap();
    assert!(matches!(done, Some(RecoveryOutcome::RolledBack { .. })));
    assert_eq!(lab.writer.switch_pending().unwrap(), Some(other));
    assert_eq!(lab.machine(), before);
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

/// A pre-wording-change journal carries its original proof and legacy instructions. Recovery
/// settles the actual switch, not a newly rendered preview of a different version.
#[test]
fn old_words_in_an_interrupted_revert_do_not_prevent_recovery() {
    let lab = Lab::new();
    let before = lab.machine();
    let batch = lab.take_over();
    assert!(lab.killed(&batch, STEPS[0]));
    let mut state = lab.state();
    let journal = state.pending.as_mut().unwrap();
    journal.binding = sha256_hex("整批退回到接管前".as_bytes());
    journal.pre_legacy_entries[0].note =
        "手动入口：若接管后再次运行导致旧标记写回，Continuo 会报警并暂停相关落点。".into();
    lab.with(|_| false, |_, lock| store::save_state(lock, &state))
        .unwrap();
    let outcome = lab.with(|_| false, |t, lock| t.recover(lock)).unwrap();
    assert!(matches!(outcome, Some(RecoveryOutcome::RolledBack { .. })));
    lab.revert(&batch, &[], |_| false).unwrap();
    assert_eq!(lab.machine(), before);
    lab.closed(&batch);
}

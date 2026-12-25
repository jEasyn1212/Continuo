//! One question at a time to each program of this machine, and what it answered last. Kept in
//! memory only: another process asks for itself.
use super::version_probe::{Answer, Basis, Question, CANCELLED, TIMEOUT};
use crate::v2::contract::cancel;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Condvar, Mutex, MutexGuard},
    time::{Duration, Instant},
};

/// How long a page may show an answer that cannot be remembered, so the reads that follow each
/// other on one page rest on one question.
const RECENT: Duration = Duration::from_secs(10);

/// How often one that waits for somebody else's question looks whether its call was cancelled.
const LOOK: Duration = Duration::from_millis(50);

/// The answer of a page while the program is still being asked ([`Want::Shown`]).
pub(super) const ASKING: &str = "asking";

/// What an operation can use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Want {
    /// Asked after this moment: something is about to be written.
    Fresh,
    /// The answer of a program that is still the same one; `recent` also one a page has just
    /// shown.
    Known { recent: bool },
    /// Whatever can be said without waiting: [`ASKING`] while the program is being asked.
    Shown,
}

#[derive(Clone)]
struct Last {
    answer: Answer,
    /// What the program was when it answered; `None` when nobody can tell whether it is still
    /// the same.
    basis: Option<Basis>,
    asked: Instant,
    came: Instant,
}

impl Last {
    fn holds(&self, basis: &Option<Basis>, recent: bool) -> bool {
        let same = self.basis == *basis;
        let version = matches!(self.answer, Answer::Version(_));
        same && (version && basis.is_some() || recent && self.came.elapsed() < RECENT)
    }

    /// Good enough for one that waits since `began` and is about to write: the question was put
    /// after that, or the program let the one before run out of time. Not asking it a second
    /// time then costs nothing: without an answer nothing is written for it.
    fn since(&self, began: Instant) -> bool {
        self.asked >= began || self.came >= began && self.answer == Answer::Silent(TIMEOUT)
    }
}

impl Want {
    fn takes(self, last: &Last, basis: &Option<Basis>) -> bool {
        match self {
            Want::Fresh => false,
            Want::Known { recent } => last.holds(basis, recent),
            Want::Shown => last.holds(basis, true),
        }
    }
}

#[derive(Default)]
struct Slot {
    asking: bool,
    last: Option<Last>,
}

type Slots = BTreeMap<PathBuf, Slot>;
static SLOTS: Mutex<Slots> = Mutex::new(BTreeMap::new());
static ANSWERED: Condvar = Condvar::new();

fn slots() -> MutexGuard<'static, Slots> {
    SLOTS.lock().unwrap_or_else(|e| e.into_inner())
}

/// What needs no waiting: an answer the program gave before, if `want` takes it.
pub(super) fn at_once(question: &Question, want: Want) -> Option<Answer> {
    let basis = question.basis();
    let slots = slots();
    let last = slots.get(question.program())?.last.as_ref()?;
    want.takes(last, &basis).then(|| last.answer.clone())
}

pub(super) fn ask(question: Question, patience: Duration, want: Want) -> Answer {
    let basis = question.basis();
    let mut slots = slots();
    let began = Instant::now();
    let mut joined = false;
    loop {
        let slot = slots.entry(question.program().into()).or_default();
        if let Some(last) = &slot.last {
            // One that was waited for counts whatever it is.
            let waited = joined && !slot.asking || want == Want::Fresh && last.since(began);
            if waited || want.takes(last, &basis) {
                return last.answer.clone();
            }
        }
        if !slot.asking {
            slot.asking = true;
            break;
        }
        match want {
            Want::Shown => return Answer::Silent(ASKING),
            Want::Known { .. } => joined = true,
            Want::Fresh => {}
        }
        // A cancelled call leaves the one before it alone and waits no longer.
        if cancel::cancelled() {
            return Answer::Silent(CANCELLED);
        }
        let woken = ANSWERED.wait_timeout(slots, LOOK);
        slots = woken.unwrap_or_else(|e| e.into_inner()).0;
    }
    drop(slots);
    let turn = Turn(question.program().into());
    if want != Want::Shown {
        return turn.take(&question, patience);
    }
    let asked = std::thread::Builder::new().spawn(move || turn.take(&question, patience));
    Answer::Silent(match asked {
        Ok(_) => ASKING,
        Err(_) => "failed",
    })
}

/// The right to ask one program, given back however it ends.
struct Turn(PathBuf);

impl Turn {
    fn take(self, question: &Question, patience: Duration) -> Answer {
        let before = question.basis();
        let asked = Instant::now();
        let answer = question.put(patience);
        let last = Last {
            answer: answer.clone(),
            // Replaced while it was asked: nobody knows which one answered.
            basis: before.filter(|b| question.basis().as_ref() == Some(b)),
            asked,
            came: Instant::now(),
        };
        // Whoever waits for this one asks again by themselves when it was cut short.
        let cut = answer == Answer::Silent(CANCELLED);
        slots().entry(self.0.clone()).or_default().last = (!cut).then_some(last);
        answer
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        if let Some(slot) = slots().get_mut(Path::new(&self.0)) {
            slot.asking = false;
        }
        ANSWERED.notify_all();
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::super::{
        probes::Probes,
        version_probe::{self, Source},
    };
    use super::*;
    use crate::v2::{
        contract::{LegacyDirs, PathGuard},
        programs::Programs,
    };
    use std::{fs, os::unix::fs::PermissionsExt, thread};

    /// Longer than anything here needs, however busy the machine is.
    const LONG: Duration = Duration::from_secs(60);
    const KNOWN: Want = Want::Known { recent: false };
    const RECENTLY: Want = Want::Known { recent: true };

    /// A HOME with a Hermes installed from its source: the program in `~/.local/bin` starts the
    /// code, which counts its starts and answers once `open` is there.
    struct Desk {
        _tmp: tempfile::TempDir,
        home: PathBuf,
        root: PathBuf,
        guard: PathGuard,
    }

    impl Desk {
        fn new() -> Self {
            let tmp = tempfile::tempdir().unwrap();
            let home = tmp.path().canonicalize().unwrap();
            let guard = PathGuard::new(home.clone(), LegacyDirs::new(&home, None)).unwrap();
            let root = home.join(".hermes/hermes-agent");
            let desk = Desk {
                _tmp: tmp,
                home,
                root,
                guard,
            };
            desk.run(
                &desk.root.join("hermes"),
                "echo x >> \"${0%/*}/starts\"\n\
                 until [ -e \"${0%/*}/open\" ]; do sleep 0.05; done\n\
                 echo \"Hermes Agent v$(cat \"${0%/*}/VERSION\")\"",
            );
            let own = format!("exec \"{}/hermes\" \"$@\"", desk.root.display());
            desk.run(&desk.home.join(".local/bin/hermes"), &own);
            desk.put("VERSION", "0.22.5");
            desk.put(".git/HEAD", "ref: refs/heads/main\n");
            desk.put(".git/refs/heads/main", &"a".repeat(40));
            desk
        }

        fn put(&self, name: &str, text: &str) {
            let path = self.root.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }

        fn run(&self, path: &Path, script: &str) {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, format!("#!/bin/sh\n{script}\n")).unwrap();
            fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
        }

        fn question(&self) -> Question {
            match version_probe::hermes(&self.guard, &Programs::of(&self.home)) {
                Source::Ask(question) => question,
                Source::Said(answer) => panic!("{answer:?}"),
            }
        }

        fn ask(&self, want: Want) -> Answer {
            ask(self.question(), LONG, want)
        }

        fn starts(&self) -> usize {
            let all = fs::read_to_string(self.root.join("starts")).unwrap_or_default();
            all.lines().count()
        }
    }

    fn said(version: &str) -> Answer {
        Answer::Version(version.into())
    }

    #[test]
    fn a_page_does_not_wait_and_everyone_rests_on_one_question() {
        let desk = Desk::new();
        // Nobody can tell whether this one stays the same.
        fs::remove_dir_all(desk.root.join(".git")).unwrap();
        for _ in 0..3 {
            assert_eq!(desk.ask(Want::Shown), Answer::Silent(ASKING));
        }
        thread::scope(|scope| {
            let all: Vec<_> = (0..3).map(|_| scope.spawn(|| desk.ask(RECENTLY))).collect();
            desk.put("open", "");
            for one in all {
                assert_eq!(one.join().unwrap(), said("0.22.5"));
            }
        });
        // What the page was waiting for is there when it looks again.
        assert_eq!(desk.ask(Want::Shown), said("0.22.5"));
        assert_eq!(desk.starts(), 1);
        // Elsewhere, and before something is written, it is asked again.
        assert_eq!(desk.ask(KNOWN), said("0.22.5"));
        assert_eq!(desk.ask(Want::Fresh), said("0.22.5"));
        assert_eq!(desk.starts(), 3);
    }

    /// A page that looks under the lock starts nothing there: it says that the answer is still
    /// to come, and the program is asked once the lock is free.
    #[test]
    fn a_page_starts_nothing_before_it_gave_the_lock_back() {
        let desk = Desk::new();
        desk.put("open", "");
        let program = desk.question().program().to_owned();
        let page = || Probes::default().next_operation(Want::Shown, true);
        let probes = page();
        let told = probes.ask("hermes", &desk.guard);
        assert_eq!(told, Some(Answer::Silent(ASKING)));
        assert!(!slots().contains_key(&program));
        assert!(probes.needed().is_empty());

        probes.start_asking(&desk.guard);
        assert!(slots().contains_key(&program));
        while page().ask("hermes", &desk.guard) != Some(said("0.22.5")) {
            thread::sleep(LOOK);
        }
        // Whoever has its answer asks nobody afterwards.
        page().start_asking(&desk.guard);
        assert_eq!(desk.starts(), 1);
    }

    #[test]
    fn an_answer_is_remembered_while_the_code_that_runs_is_the_same() {
        let desk = Desk::new();
        desk.put("open", "");
        let mut starts = 0;
        let mut asked = |version: &str, more: usize| {
            for _ in 0..2 {
                assert_eq!(desk.ask(KNOWN), said(version));
            }
            starts += more;
            assert_eq!(desk.starts(), starts);
        };
        asked("0.22.5", 1);
        // Another commit, with the program in ~/.local/bin and the version files as they were.
        desk.put(".git/refs/heads/main", &"b".repeat(40));
        asked("0.22.5", 1);
        desk.put(".git/HEAD", &"c".repeat(40));
        asked("0.22.5", 1);
        // Git packs its branches now and then.
        desk.put(".git/HEAD", "ref: refs/heads/main\n");
        fs::remove_file(desk.root.join(".git/refs/heads/main")).unwrap();
        let packed = format!("# pack-refs\n{} refs/heads/main\n", "b".repeat(40));
        desk.put(".git/packed-refs", &packed);
        asked("0.22.5", 1);
        // Edited in place, on the same commit.
        desk.put("VERSION", "0.22.60");
        asked("0.22.60", 1);
        let own = desk.home.join(".local/bin/hermes");
        let text = fs::read_to_string(&own).unwrap();
        fs::write(&own, format!("{text}\n")).unwrap();
        asked("0.22.60", 1);
        // Before something is written it is asked all the same, and that answer counts.
        assert_eq!(desk.ask(Want::Fresh), said("0.22.60"));
        starts_again(&desk);
    }

    /// No checkout to go by, or none that can be read: asked every time.
    fn starts_again(desk: &Desk) {
        for head in ["ref: refs/heads/../../x\n", "ref: refs/heads/gone\n", ""] {
            desk.put(".git/HEAD", head);
            let before = desk.starts();
            desk.ask(KNOWN);
            desk.ask(KNOWN);
            assert_eq!(desk.starts(), before + 2, "{head:?}");
        }
    }

    /// Several that are about to write wait for the one question that was put after all of them
    /// began, not for one each. The one before them does not count.
    #[test]
    fn those_about_to_write_share_a_question_that_began_after_them() {
        let desk = Desk::new();
        thread::scope(|scope| {
            assert_eq!(desk.ask(Want::Shown), Answer::Silent(ASKING));
            let all: Vec<_> = (0..4)
                .map(|_| scope.spawn(|| desk.ask(Want::Fresh)))
                .collect();
            thread::sleep(Duration::from_millis(300));
            desk.put("open", "");
            for one in all {
                assert_eq!(one.join().unwrap(), said("0.22.5"));
            }
        });
        // One more for somebody who came late to the first of them.
        assert!((2..=3).contains(&desk.starts()), "{}", desk.starts());
    }

    /// A cancelled call stops waiting, and stops the program when it is the one that asked.
    /// Whoever waited for that answer asks again.
    #[test]
    fn a_cancelled_question_ends_and_is_nobodys_answer() {
        let desk = Desk::new();
        let token = cancel::Cancel::new();
        thread::scope(|scope| {
            let cut = scope.spawn(|| cancel::scope(&token, || desk.ask(Want::Fresh)));
            while desk.starts() == 0 {
                thread::sleep(Duration::from_millis(10));
            }
            let other = scope.spawn(|| desk.ask(KNOWN));
            let waits = scope.spawn(|| cancel::scope(&token, || desk.ask(Want::Fresh)));
            thread::sleep(Duration::from_millis(100));
            token.cancel();
            assert_eq!(cut.join().unwrap(), Answer::Silent(CANCELLED));
            assert_eq!(waits.join().unwrap(), Answer::Silent(CANCELLED));
            desk.put("open", "");
            assert_eq!(other.join().unwrap(), said("0.22.5"));
        });
        assert_eq!(desk.starts(), 2);
    }

    /// One that lets the time run out while somebody waits to write is not asked again for them.
    #[test]
    fn a_question_that_ran_out_of_time_is_not_put_again_for_those_who_waited() {
        let desk = Desk::new();
        let short = Duration::from_secs(2);
        assert_eq!(
            ask(desk.question(), short, Want::Shown),
            Answer::Silent(ASKING)
        );
        assert_eq!(
            ask(desk.question(), short, Want::Fresh),
            Answer::Silent(TIMEOUT)
        );
        assert_eq!(desk.starts(), 1);
        desk.put("open", "");
        assert_eq!(desk.ask(Want::Fresh), said("0.22.5"));
    }

    /// What did not answer is not remembered, only shown for a moment.
    #[test]
    fn no_answer_is_asked_for_again() {
        let desk = Desk::new();
        let code = desk.root.join("hermes");
        desk.run(&code, "echo x >> \"${0%/*}/starts\"\nexit 3");
        assert_eq!(desk.ask(KNOWN), Answer::Silent("failed"));
        assert_eq!(desk.ask(Want::Shown), Answer::Silent("failed"));
        assert_eq!(desk.starts(), 1);
        assert_eq!(desk.ask(KNOWN), Answer::Silent("failed"));
        assert_eq!(desk.starts(), 2);
    }
}

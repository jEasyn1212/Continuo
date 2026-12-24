//! One question at a time to each program of this machine, and what it answered last. Kept in
//! memory only: another process asks for itself.
use super::version_probe::{Answer, Basis, Question};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Condvar, Mutex, MutexGuard},
    time::{Duration, Instant},
};

/// How long a page may show an answer that cannot be remembered, so the reads that follow each
/// other on one page rest on one question.
const RECENT: Duration = Duration::from_secs(10);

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
    came: Instant,
}

impl Last {
    fn holds(&self, basis: &Option<Basis>, recent: bool) -> bool {
        let same = self.basis == *basis;
        let version = matches!(self.answer, Answer::Version(_));
        same && (version && basis.is_some() || recent && self.came.elapsed() < RECENT)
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

pub(super) fn ask(question: Question, patience: Duration, want: Want) -> Answer {
    let basis = question.basis();
    let mut slots = slots();
    let mut joined = false;
    loop {
        let slot = slots.entry(question.program().into()).or_default();
        if let Some(last) = &slot.last {
            let usable = match want {
                Want::Fresh => false,
                Want::Known { recent } => last.holds(&basis, recent),
                Want::Shown => last.holds(&basis, true),
            };
            // One that was waited for counts whatever it is.
            if usable || joined && !slot.asking {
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
        slots = ANSWERED.wait(slots).unwrap_or_else(|e| e.into_inner());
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
        let answer = question.put(patience);
        let last = Last {
            answer: answer.clone(),
            // Replaced while it was asked: nobody knows which one answered.
            basis: before.filter(|b| question.basis().as_ref() == Some(b)),
            came: Instant::now(),
        };
        slots().entry(self.0.clone()).or_default().last = Some(last);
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
    use super::super::version_probe::{self, Source};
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

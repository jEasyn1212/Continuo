//! How often in a row macOS did not verify the device owner (review B recheck M3 F7).
//!
//! An agent that opens its own pseudo-terminal may ask for a high-risk confirmation again and
//! again, until the person gives in to the dialog. So after [`LIMIT`] dialogs in a row that
//! were declined, failed or left alone, no dialog comes up for [`PAUSE`]. Only a verification
//! that passes starts the count anew: after the pause there is one dialog, and one that is not
//! passed begins the next pause.
//!
//! * The count belongs to the user account of this computer, not to a process, a terminal or
//!   HOME: it is kept below the account's own home directory, whatever HOME says.
//! * A dialog counts from the moment before it appears, so ending the process that asked does
//!   not take it back, and dialogs asked for side by side count one by one. What never became
//!   a dialog does not count: declined in the interface, stale, or nothing that could show one.
//! * Time is the time since this computer started, sleep included, which no change of the clock
//!   moves. After a restart the pause is over when the computer has run that long.
//! * A record nobody can make sense of starts a new pause; one that cannot be read or written
//!   refuses, and says which file it is.
//!
//! This keeps dialogs from wearing a person down. It does not hold up a program that runs as
//! this user and edits the record.
use super::{
    error::Code,
    paths::{read_private, sweep, write_private, Held, LocalPaths, PathGuard},
};
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{fs, io::ErrorKind, path::PathBuf, time::Duration};

pub(super) const LIMIT: u32 = 3;
pub(super) const PAUSE: Duration = Duration::from_secs(5 * 60);
/// Only for reading and writing the record; no dialog is ever open meanwhile.
const TURN: Duration = Duration::from_secs(5);

/// Not what the transaction lock calls its files: whoever takes that one clears those away,
/// and this record is written without it.
const UNFINISHED: &str = ".owner-checks.tmp-";

/// The record of this account.
pub(super) struct Attempts {
    guard: PathGuard,
    paths: LocalPaths,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    format: u32,
    /// In a row, the dialogs that are open now included.
    failures: u32,
    /// Which start of the computer `at` counts from.
    boot: String,
    /// Seconds from that start to the last of them.
    at: u64,
    /// Tells this record from every other one.
    id: String,
}

/// Now, by a clock nobody sets.
#[derive(Debug, Clone)]
pub(super) struct Now {
    boot: String,
    at: u64,
}

/// A dialog that is about to appear.
pub(super) struct Shown {
    before: Option<Record>,
    counted: Record,
}

impl Record {
    fn new(failures: u32, now: &Now) -> Self {
        Self {
            format: 1,
            failures,
            boot: now.boot.clone(),
            at: now.at,
            id: uuid::Uuid::new_v4().to_string(),
        }
    }

    /// `None` when the record cannot be true.
    fn left(&self, now: &Now) -> Option<Duration> {
        if self.format != 1 {
            return None;
        }
        if self.failures < LIMIT {
            return Some(Duration::ZERO);
        }
        let passed = match self.boot == now.boot {
            true => now.at.checked_sub(self.at)?,
            false => now.at,
        };
        Some(PAUSE.saturating_sub(Duration::from_secs(passed)))
    }
}

impl Attempts {
    pub fn new(guard: PathGuard) -> Self {
        let paths = LocalPaths::for_home(guard.home());
        Self { guard, paths }
    }

    fn file(&self) -> PathBuf {
        self.paths.state().join("owner-checks.json")
    }

    /// Refuses while the pause lasts. Creates nothing.
    pub fn open(&self) -> Result<()> {
        match fs::symlink_metadata(self.file()) {
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
            _ => self.held(|| self.current(&now()?).map(drop)),
        }
    }

    /// Counts a dialog right before it appears, or refuses while the pause lasts.
    pub fn show(&self) -> Result<Shown> {
        self.held(|| {
            let now = now()?;
            let before = self.current(&now)?;
            let failures = before.as_ref().map_or(0, |r| r.failures);
            let counted = Record::new(failures.saturating_add(1), &now);
            self.write(&counted)?;
            Ok(Shown { before, counted })
        })
    }

    /// The owner was verified: whatever came before does not count any more.
    pub fn passed(&self) {
        // The person did verify. A count that stays only means an earlier pause next time.
        let _ = self.held(|| self.write(&Record::new(0, &now()?)));
    }

    /// The dialog was answered with no, failed or was left alone: the pause runs from now, and
    /// the dialog counts even when one beside it passed in the meantime.
    pub fn refused(&self) {
        // Counted already when it appeared.
        let _ = self.held(|| {
            let now = now()?;
            let failures = self.read()?.flatten().map_or(LIMIT, |r| r.failures);
            self.write(&Record::new(failures.max(1), &now))
        });
    }

    /// There was no dialog after all.
    pub fn never_shown(&self, shown: Shown) {
        let _ = self.held(|| match self.read()? {
            Some(Some(record)) if record == shown.counted => match &shown.before {
                Some(before) => self.write(before),
                None => self.write(&Record::new(0, &now()?)),
            },
            _ => Ok(()),
        });
    }

    fn current(&self, now: &Now) -> Result<Option<Record>> {
        let Some(record) = self.read()? else {
            return Ok(None);
        };
        match record.and_then(|r| r.left(now).map(|left| (r, left))) {
            Some((record, Duration::ZERO)) => Ok(Some(record)),
            Some((_, left)) => Err(paused(left)),
            // As good as a pause that begins now; it ends by itself like any other.
            None => {
                self.write(&Record::new(LIMIT, now))?;
                Err(paused(PAUSE))
            }
        }
    }

    /// `None`: there is no record. `Some(None)`: there is one, but not one of ours.
    fn read(&self) -> Result<Option<Option<Record>>> {
        match read_private(&self.guard, &self.file()) {
            Ok(text) => Ok(text.map(|text| serde_json::from_str(&text).ok())),
            Err(e) if Code::InvalidFormat.is(&e) || Code::TooLarge.is(&e) => Ok(Some(None)),
            Err(e) => Err(e),
        }
    }

    fn write(&self, record: &Record) -> Result<()> {
        let text = serde_json::to_string(record)?;
        write_private(&self.guard, &self.file(), &text, UNFINISHED)
    }

    /// One process at a time. What goes wrong with the files is a refusal that says so.
    fn held<T>(&self, call: impl FnOnce() -> Result<T>) -> Result<T> {
        let lock = self.paths.state().join("owner-checks.lock");
        let busy = || Code::Busy.err("the record of earlier verifications is in use");
        let run = || {
            let _held = Held::take(&self.guard, &self.paths, &lock, TURN, busy)?;
            sweep(&self.paths.state(), UNFINISHED);
            call()
        };
        run().map_err(|e| {
            if Code::NeedsLocalConfirmation.is(&e) || Code::Cancelled.is(&e) {
                e
            } else {
                unreadable(e)
            }
        })
    }
}

fn paused(left: Duration) -> Error {
    // Rounded up, so waiting that long is always enough.
    let left = left.as_secs().max(1);
    let wait = match (left / 60, left % 60) {
        (0, s) => format!("{s} 秒"),
        (m, 0) => format!("{m} 分钟"),
        (m, s) => format!("{m} 分 {s} 秒"),
    };
    Code::NeedsLocalConfirmation
        .err(format!(
            "系统验证连续 {LIMIT} 次没有通过，暂时不再弹出；再等 {wait}后重试，没有做任何改动"
        ))
        .details(json!({"reason": "owner_paused", "wait_seconds": left}))
}

pub(super) fn unreadable(e: Error) -> Error {
    const FILE: &str = "~/.config/continuo/state/owner-checks.json";
    Code::NeedsLocalConfirmation
        .err(format!(
            "读写不了系统验证的次数记录，不能弹出系统验证，没有做任何改动；\
             检查 {FILE} 和它所在文件夹的权限，或者把这个文件移走，再重试"
        ))
        .details(json!({"reason": "owner_count_unreadable", "file": FILE, "why": e.code}))
}

fn now() -> Result<Now> {
    let mut now = clock()?;
    now.at += super::owner::skew();
    Ok(now)
}

#[cfg(unix)]
fn seconds(clock: libc::clockid_t) -> Result<u64> {
    let mut time = std::mem::MaybeUninit::<libc::timespec>::uninit();
    // SAFETY: clock_gettime fills the struct when it answers 0.
    let time = unsafe {
        if libc::clock_gettime(clock, time.as_mut_ptr()) != 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        time.assume_init()
    };
    u64::try_from(time.tv_sec).map_err(|_| Code::Internal.err("the computer's clock is wrong"))
}

/// Since the computer started, sleep included. Setting the time does not move it.
#[cfg(target_os = "macos")]
fn clock() -> Result<Now> {
    let mut buffer = [0u8; 64];
    let mut len = buffer.len();
    // SAFETY: the name ends in NUL; sysctl writes at most `len` bytes into the live buffer.
    let answer = unsafe {
        libc::sysctlbyname(
            c"kern.bootsessionuuid".as_ptr(),
            buffer.as_mut_ptr().cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    if answer != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    let boot = String::from_utf8_lossy(&buffer[..len]);
    Ok(Now {
        boot: boot.trim_end_matches('\0').to_owned(),
        at: seconds(libc::CLOCK_MONOTONIC_RAW)?,
    })
}

#[cfg(target_os = "linux")]
fn clock() -> Result<Now> {
    Ok(Now {
        boot: fs::read_to_string("/proc/sys/kernel/random/boot_id")?
            .trim()
            .to_owned(),
        at: seconds(libc::CLOCK_BOOTTIME)?,
    })
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn clock() -> Result<Now> {
    Err(Code::NotImplemented.err("no clock that nobody sets on this system"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::v2::contract::{owner::testing::later, LegacyDirs};

    fn lab() -> (tempfile::TempDir, Attempts) {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap();
        let guard = PathGuard::new(home.clone(), LegacyDirs::new(&home, None)).unwrap();
        (tmp, Attempts::new(guard))
    }

    fn wait(refused: Result<impl Sized>) -> u64 {
        let e = refused.err().expect("a pause");
        assert_eq!(e.code, "needs_local_confirmation", "{e}");
        e.details.unwrap()["wait_seconds"].as_u64().unwrap()
    }

    /// The process that asked may be gone before the dialog is answered.
    #[test]
    fn dialogs_count_from_the_moment_they_appear() {
        let (_tmp, attempts) = lab();
        attempts.open().unwrap();
        assert!(
            !attempts.paths.config_dir().exists(),
            "looking leaves nothing"
        );
        for _ in 0..LIMIT {
            attempts.open().unwrap();
            attempts.show().unwrap();
        }
        assert!((299..=300).contains(&wait(attempts.open())));
        assert!((299..=300).contains(&wait(attempts.show())));
    }

    #[test]
    fn dialogs_side_by_side_count_one_by_one() {
        let (_tmp, attempts) = lab();
        let open: Vec<_> = (0..LIMIT).map(|_| attempts.show().unwrap()).collect();
        wait(attempts.show());
        // One passes; the next one fails, and that is one again.
        attempts.passed();
        attempts.refused();
        assert_eq!(attempts.read().unwrap().flatten().unwrap().failures, 1);
        // A dialog that never appeared changes nothing that happened since.
        for shown in open {
            attempts.never_shown(shown);
        }
        assert_eq!(attempts.read().unwrap().flatten().unwrap().failures, 1);
        let shown = attempts.show().unwrap();
        attempts.never_shown(shown);
        assert_eq!(attempts.read().unwrap().flatten().unwrap().failures, 1);
    }

    #[test]
    fn what_a_killed_write_left_goes_with_the_next_one() {
        let (_tmp, attempts) = lab();
        attempts.show().unwrap();
        let state = attempts.paths.state();
        let left = state.join(format!("{UNFINISHED}aB3xYz"));
        let other = state.join(".tmp-aB3xYz");
        for path in [&left, &other] {
            fs::write(path, "left").unwrap();
        }
        attempts.show().unwrap();
        assert!(!left.exists() && other.exists());
    }

    #[test]
    fn a_pause_is_measured_since_the_computer_started() {
        let now = |boot: &str, at| Now {
            boot: boot.into(),
            at,
        };
        let record = Record::new(LIMIT, &now("a", 1000));
        let left = |boot, at| record.left(&now(boot, at)).map(|d| d.as_secs());
        assert_eq!(left("a", 1000), Some(300));
        assert_eq!(left("a", 1299), Some(1));
        assert_eq!(left("a", 1300), Some(0));
        assert_eq!(left("a", 999), None, "from the future");
        // After a restart: over once the computer has run for that long.
        assert_eq!(left("b", 20), Some(280));
        assert_eq!(left("b", 300), Some(0));
        assert_eq!(
            Record::new(LIMIT - 1, &now("a", 1)).left(&now("a", 1)),
            Some(Duration::ZERO)
        );
        // Two looks at the real clock.
        let (one, two) = (clock().unwrap(), clock().unwrap());
        assert!(one.boot == two.boot && !one.boot.is_empty() && one.at <= two.at);
    }

    /// Damaged is not the same as empty, and it ends by itself.
    #[test]
    fn a_damaged_record_is_a_pause_from_now_on() {
        let (_tmp, attempts) = lab();
        attempts.show().unwrap();
        let whole = fs::read_to_string(attempts.file()).unwrap();
        let future = whole.replace("\"failures\":1", "\"failures\":9");
        let future = future.replace("\"at\":", "\"at\":9");
        for text in ["", "{}", "\u{0}", &whole.replace(":1,", ":7,"), &future] {
            fs::write(attempts.file(), text).unwrap();
            assert!((299..=300).contains(&wait(attempts.open())), "{text}");
            later(PAUSE - Duration::from_secs(5));
            assert!(wait(attempts.open()) <= 5);
            later(Duration::from_secs(5));
            attempts.open().unwrap();
        }
        fs::write(attempts.file(), [0xff, 0xfe]).unwrap();
        wait(attempts.open());
    }

    #[cfg(unix)]
    #[test]
    fn a_record_out_of_reach_says_which_file_it_is() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let (tmp, attempts) = lab();
        let refused = || {
            for e in [attempts.open().unwrap_err(), attempts.show().err().unwrap()] {
                assert_eq!(e.code, "needs_local_confirmation");
                assert!(e.message.contains("state/owner-checks.json"), "{e}");
                let details = e.details.unwrap();
                assert_eq!(details["reason"], "owner_count_unreadable", "{details}");
            }
        };
        attempts.show().unwrap();
        let file = attempts.file();
        fs::set_permissions(&file, fs::Permissions::from_mode(0)).unwrap();
        // Root reads everything.
        if fs::read(&file).is_err() {
            refused();
        }
        fs::remove_file(&file).unwrap();
        fs::create_dir(&file).unwrap();
        refused();
        fs::remove_dir(&file).unwrap();
        symlink(tmp.path().join("elsewhere"), &file).unwrap();
        refused();
        // Out of the way, as the message says.
        fs::rename(&file, tmp.path().join("aside")).unwrap();
        attempts.open().unwrap();
        attempts.show().unwrap();
    }
}

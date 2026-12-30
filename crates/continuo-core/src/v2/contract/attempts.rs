//! How often in a row macOS did not verify the device owner (review B recheck M3 F7).
//!
//! An agent that opens its own pseudo-terminal may ask for a high-risk confirmation again and
//! again, until the person gives in to the dialog. So after [`LIMIT`] dialogs in a row that
//! were declined, failed or left alone, no dialog comes up for [`PAUSE`]. After it there is one
//! dialog, and one that is not passed begins the next pause. The count starts anew with a
//! verification that passes, and [`FORGET`] after the last dialog that did not.
//!
//! * The count belongs to the user account of this computer, not to a process, a terminal or
//!   HOME: it is kept below the account's own home directory, whatever HOME says.
//! * A dialog counts from the moment before it appears, so ending the process that asked does
//!   not take it back, and dialogs asked for side by side count one by one. What never became
//!   a dialog does not count: declined in the interface, stale, or nothing that could show one.
//! * Time is the time since this computer started, sleep included, which no change of the clock
//!   moves. After a restart it is counted from there, so it may take longer, never shorter.
//! * A record nobody can make sense of starts a new pause that says so; one that cannot be read
//!   or written refuses, and says which file it is. Nothing here waits for a file longer than
//!   [`TURN`].
//!
//! This keeps dialogs from wearing a person down. It does not hold up a program that runs as
//! this user and edits the record, and such a program can keep the pause going: the refusal
//! says to find it, not to pass its dialog.
use super::{
    error::Code,
    limits::SETTINGS,
    paths::{read_private, sweep, write_private, Held, LocalPaths, PathGuard},
};
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{fs, io::ErrorKind, path::PathBuf, time::Duration};

pub(super) const LIMIT: u32 = 3;
pub(super) const PAUSE: Duration = Duration::from_secs(5 * 60);
/// Failures this old say nothing about somebody asking again and again.
const FORGET: Duration = Duration::from_secs(24 * 60 * 60);
/// Only for reading and writing the record; no dialog is ever open meanwhile.
const TURN: Duration = Duration::from_secs(5);

/// Not what the transaction lock calls its files: whoever takes that one clears those away,
/// and this record is written without it.
const UNFINISHED: &str = ".owner-checks.tmp-";

/// As the person finds them.
const FILE: &str = "~/.config/continuo/state/owner-checks.json";
const LOCK: &str = "~/.config/continuo/state/owner-checks.lock";

/// The record of this account.
pub(super) struct Attempts {
    guard: PathGuard,
    paths: LocalPaths,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    format: u32,
    /// In a row, without the dialogs in `open`.
    failures: u32,
    /// Which start of the computer the times count from.
    boot: String,
    /// Seconds from that start to the last of the failures.
    at: u64,
    /// Dialogs nobody has said the end of. They count like failures: the process that asked may
    /// be gone.
    open: Vec<Open>,
    /// How many there were before is not known; `failures` stands for that.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    damaged: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Open {
    id: String,
    at: u64,
}

/// Now, by a clock nobody sets.
#[derive(Debug, Clone)]
pub(super) struct Now {
    boot: String,
    at: u64,
}

/// A dialog that is about to appear.
pub(super) struct Shown {
    id: String,
}

/// The record as the version before wrote it: open dialogs were part of `failures`, and nobody
/// can tell them apart. It says nothing any more, and is no damage either.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct Earlier {
    format: u32,
    failures: u32,
    boot: String,
    at: u64,
    id: uuid::Uuid,
}

impl Record {
    fn new(failures: u32, now: &Now) -> Self {
        Self {
            format: 1,
            failures,
            boot: now.boot.clone(),
            at: now.at,
            open: Vec::new(),
            damaged: false,
        }
    }

    fn damaged(now: &Now) -> Self {
        Self {
            damaged: true,
            ..Self::new(LIMIT, now)
        }
    }

    fn count(&self) -> u32 {
        (self.failures).saturating_add(u32::try_from(self.open.len()).unwrap_or(u32::MAX))
    }

    /// The end of the last dialog, or its beginning while it is open.
    fn last(&self) -> u64 {
        self.open.iter().map(|o| o.at).fold(self.at, u64::max)
    }

    /// The record as it counts `now`; `None` when it cannot be true.
    fn at(mut self, now: &Now) -> Option<Self> {
        if self.format != 1 {
            return None;
        }
        if self.boot != now.boot {
            // No dialog outlives a restart, and how long ago that was nobody can tell.
            self.failures = self.count();
            self.open.clear();
            self.boot = now.boot.clone();
            self.at = 0;
        }
        let passed = now.at.checked_sub(self.last())?;
        if passed >= FORGET.as_secs() {
            return Some(Self::new(0, now));
        }
        // No dialog stays open this long.
        let (open, over) =
            (self.open.into_iter()).partition(|o| now.at.saturating_sub(o.at) < PAUSE.as_secs());
        self.open = open;
        for Open { at, .. } in over {
            self.failures = self.failures.saturating_add(1);
            self.at = self.at.max(at);
        }
        Some(self)
    }

    /// Of a record that counts `now`.
    fn left(&self, now: &Now) -> Duration {
        if self.count() < LIMIT {
            return Duration::ZERO;
        }
        PAUSE.saturating_sub(Duration::from_secs(now.at.saturating_sub(self.last())))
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
            let mut record = self.current(&now)?;
            let id = uuid::Uuid::new_v4().to_string();
            record.open.push(Open {
                id: id.clone(),
                at: now.at,
            });
            self.write(&record)?;
            Ok(Shown { id })
        })
    }

    /// The owner was verified: whatever came before does not count any more.
    pub fn passed(&self) {
        // The person did verify. A count that stays only means an earlier pause next time.
        let _ = self.held(|| self.write(&Record::new(0, &now()?)));
    }

    /// The dialog was answered with no, failed or was left alone: the pause runs from now, and
    /// the dialog counts even when one beside it passed in the meantime.
    pub fn refused(&self, shown: Shown) {
        // Counted already when it appeared.
        let _ = self.held(|| {
            let now = now()?;
            let mut record = match self.read()? {
                // Moved away while the dialog was open: this one is the first.
                None => Record::new(0, &now),
                Some(record) => match record.and_then(|r| r.at(&now)) {
                    Some(record) => record,
                    None => return self.write(&Record::damaged(&now)),
                },
            };
            record.open.retain(|o| o.id != shown.id);
            record.failures = record.failures.saturating_add(1);
            record.at = now.at;
            self.write(&record)
        });
    }

    /// There was no dialog after all: only this one is taken back.
    pub fn never_shown(&self, shown: Shown) {
        let _ = self.held(|| match self.read()?.flatten() {
            Some(mut record) if record.open.iter().any(|o| o.id == shown.id) => {
                record.open.retain(|o| o.id != shown.id);
                self.write(&record)
            }
            _ => Ok(()),
        });
    }

    fn current(&self, now: &Now) -> Result<Record> {
        let record = match self.read()? {
            None => return Ok(Record::new(0, now)),
            Some(record) => record.and_then(|r| r.at(now)),
        };
        let record = match record {
            Some(record) => record,
            // As good as a pause that begins now; it ends by itself like any other.
            None => {
                let record = Record::damaged(now);
                self.write(&record)?;
                record
            }
        };
        match record.left(now) {
            Duration::ZERO => Ok(record),
            left => Err(paused(&record, left)),
        }
    }

    /// `None`: there is no record. `Some(None)`: there is one, but not one of ours.
    fn read(&self) -> Result<Option<Option<Record>>> {
        match read_private(&self.guard, &self.file(), &SETTINGS) {
            Ok(text) => Ok(text
                .filter(|text| !serde_json::from_str::<Earlier>(text).is_ok_and(|e| e.format == 1))
                .map(|text| serde_json::from_str(&text).ok())),
            Err(e) if Code::InvalidFormat.is(&e) || Code::TooLarge.is(&e) => Ok(Some(None)),
            Err(e) => Err(e),
        }
    }

    fn write(&self, record: &Record) -> Result<()> {
        let text = serde_json::to_string(record)?;
        write_private(&self.guard, &self.file(), &text, UNFINISHED, &SETTINGS)
    }

    /// One process at a time. What goes wrong with the files is a refusal that says which one.
    fn held<T>(&self, call: impl FnOnce() -> Result<T>) -> Result<T> {
        let lock = self.paths.state().join("owner-checks.lock");
        let _held = Held::take(&self.guard, &self.paths, &lock, TURN, busy).map_err(|e| {
            match Code::NeedsLocalConfirmation.is(&e) || Code::Cancelled.is(&e) {
                true => e,
                false => out_of_reach(LOCK, e),
            }
        })?;
        sweep(&self.paths.state(), UNFINISHED);
        call().map_err(|e| match Code::NeedsLocalConfirmation.is(&e) {
            true => e,
            false => unreadable(e),
        })
    }
}

fn paused(record: &Record, left: Duration) -> Error {
    // Rounded up, so waiting that long is always enough.
    let left = left.as_secs().max(1);
    let wait = match (left / 60, left % 60) {
        (0, s) => format!("{s} 秒"),
        (m, 0) => format!("{m} 分钟"),
        (m, s) => format!("{m} 分 {s} 秒"),
    };
    let why = match record.damaged {
        true => "系统验证的次数记录坏过，不知道之前有几次没有通过，先当作已经到了上限".to_owned(),
        false => format!("系统验证连续 {LIMIT} 次没有通过"),
    };
    let mut details = json!({
        "reason": "owner_paused",
        "wait_seconds": left,
        "file": FILE,
        "next": format!(
            "如果那几次不是你点出来的，先找出并停掉在要求验证的程序，不要为了解除限制去通过它弹的框。停掉以后还被限制，可以把 {FILE} 移走。"
        ),
    });
    if record.damaged {
        details["damaged"] = json!(true);
    }
    Code::NeedsLocalConfirmation
        .err(format!(
            "{why}，暂时不再弹出；再等 {wait}后重试，没有做任何改动"
        ))
        .details(details)
}

fn busy() -> Error {
    Code::NeedsLocalConfirmation
        .err("有别的程序正占着系统验证的次数记录，不能弹出系统验证，没有做任何改动")
        .details(json!({
            "reason": "owner_count_busy",
            "file": LOCK,
            "next": format!(
                "等一下再重试。一直这样，就在终端里运行 lsof {LOCK}，看是哪个程序占着它，把那个程序停掉。"
            ),
        }))
}

pub(super) fn unreadable(e: Error) -> Error {
    out_of_reach(FILE, e)
}

fn out_of_reach(file: &str, e: Error) -> Error {
    Code::NeedsLocalConfirmation
        .err("读写不了系统验证的次数记录，不能弹出系统验证，没有做任何改动")
        .details(json!({
            "reason": "owner_count_unreadable",
            "file": file,
            "why": e.code,
            "next": format!("检查 {file} 和它所在文件夹的权限，或者把 {file} 移走，再重试。"),
        }))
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

/// Names this start of the computer: another one has another name.
#[cfg(target_os = "macos")]
pub(crate) fn boot() -> Result<String> {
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
    Ok(boot.trim_end_matches('\0').to_owned())
}

#[cfg(target_os = "linux")]
pub(crate) fn boot() -> Result<String> {
    let boot = fs::read_to_string("/proc/sys/kernel/random/boot_id")?;
    Ok(boot.trim().to_owned())
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub(crate) fn boot() -> Result<String> {
    Err(Code::NotImplemented.err("this system does not say when it started"))
}

/// Since the computer started, sleep included. Setting the time does not move it.
#[cfg(target_os = "macos")]
fn clock() -> Result<Now> {
    Ok(Now {
        boot: boot()?,
        at: seconds(libc::CLOCK_MONOTONIC_RAW)?,
    })
}

#[cfg(target_os = "linux")]
fn clock() -> Result<Now> {
    Ok(Now {
        boot: boot()?,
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

    fn count(attempts: &Attempts) -> u32 {
        attempts.read().unwrap().flatten().unwrap().count()
    }

    #[test]
    fn dialogs_side_by_side_count_one_by_one() {
        let (_tmp, attempts) = lab();
        let mut open: Vec<_> = (0..LIMIT).map(|_| attempts.show().unwrap()).collect();
        wait(attempts.show());
        // One passes; the next one fails, and that is one again.
        attempts.passed();
        attempts.refused(open.pop().unwrap());
        assert_eq!(count(&attempts), 1);
        // A dialog that never appeared changes nothing that happened since.
        for shown in open {
            attempts.never_shown(shown);
        }
        assert_eq!(count(&attempts), 1);
        let shown = attempts.show().unwrap();
        attempts.never_shown(shown);
        assert_eq!(count(&attempts), 1);
    }

    /// In whatever order they end.
    #[test]
    fn dialogs_side_by_side_that_never_appeared_leave_nothing() {
        for turned in [false, true] {
            let (_tmp, attempts) = lab();
            let mut open = [attempts.show().unwrap(), attempts.show().unwrap()];
            if turned {
                open.reverse();
            }
            for shown in open {
                attempts.never_shown(shown);
            }
            assert_eq!(count(&attempts), 0);
            // Beside one that was there, only that one stays.
            let (one, other) = (attempts.show().unwrap(), attempts.show().unwrap());
            attempts.refused(one);
            attempts.never_shown(other);
            assert_eq!(count(&attempts), 1);
        }
    }

    /// Somebody who cancels now and then is not asking again and again.
    #[test]
    fn a_day_without_a_failure_starts_the_count_anew() {
        const HOUR: Duration = Duration::from_secs(60 * 60);
        let (_tmp, attempts) = lab();
        for _ in 0..5 {
            attempts.refused(attempts.show().unwrap());
            attempts.refused(attempts.show().unwrap());
            later(FORGET);
        }
        // Less than a day is not enough, and every failure begins the day again.
        for _ in 0..LIMIT {
            attempts.refused(attempts.show().unwrap());
            later(FORGET - HOUR);
        }
        attempts.refused(attempts.show().unwrap());
        assert!((299..=300).contains(&wait(attempts.show())));
        later(FORGET);
        for _ in 0..LIMIT {
            attempts.show().unwrap();
        }
        wait(attempts.show());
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
        let left = |boot, at| {
            let now = now(boot, at);
            record.clone().at(&now).map(|r| r.left(&now).as_secs())
        };
        assert_eq!(left("a", 1000), Some(300));
        assert_eq!(left("a", 1299), Some(1));
        assert_eq!(left("a", 1300), Some(0));
        assert_eq!(left("a", 999), None, "from the future");
        // After a restart: over once the computer has run for that long.
        assert_eq!(left("b", 20), Some(280));
        assert_eq!(left("b", 300), Some(0));
        // The same for a dialog that was open when it was switched off, and for the day.
        let mut dialog = Record::new(LIMIT - 1, &now("a", 1000));
        dialog.open.push(Open {
            id: "x".into(),
            at: 2000,
        });
        let after = |at| dialog.clone().at(&now("b", at)).unwrap();
        assert_eq!(after(20).left(&now("b", 20)).as_secs(), 280);
        assert_eq!(after(FORGET.as_secs() - 1).count(), LIMIT);
        assert_eq!(after(FORGET.as_secs()).count(), 0);
        let one = Record::new(LIMIT - 1, &now("a", 1));
        assert_eq!(one.left(&now("a", 1)), Duration::ZERO);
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
        let future = whole.replace("\"at\":", "\"at\":9");
        for text in ["", "{}", "\u{0}", &whole.replace(":1,", ":7,"), &future] {
            fs::write(attempts.file(), text).unwrap();
            let e = attempts.open().unwrap_err();
            assert!(e.message.contains("记录坏过"), "{e}");
            assert_eq!(e.details.as_ref().unwrap()["damaged"], true);
            assert!((299..=300).contains(&wait(Err::<(), _>(e))), "{text}");
            later(PAUSE - Duration::from_secs(5));
            assert!(wait(attempts.open()) <= 5);
            later(Duration::from_secs(5));
            attempts.open().unwrap();
        }
        fs::write(attempts.file(), [0xff, 0xfe]).unwrap();
        wait(attempts.open());
        // Still not three in a row that anybody knows of, until one passes.
        later(PAUSE);
        attempts.refused(attempts.show().unwrap());
        assert!(attempts.open().unwrap_err().message.contains("记录坏过"));
        later(PAUSE);
        attempts.show().unwrap();
        attempts.passed();
        for _ in 0..LIMIT {
            attempts.refused(attempts.show().unwrap());
        }
        let e = attempts.open().unwrap_err();
        assert!(e.message.contains("连续 3 次"), "{e}");
    }

    /// Moved away on purpose while a dialog is open, that dialog is the first one again.
    #[test]
    fn a_record_moved_away_during_a_dialog_is_no_damage() {
        let (_tmp, attempts) = lab();
        attempts.refused(attempts.show().unwrap());
        let shown = attempts.show().unwrap();
        fs::remove_file(attempts.file()).unwrap();
        attempts.refused(shown);
        assert_eq!(count(&attempts), 1);
        attempts.open().unwrap();
        // One that was made unreadable meanwhile is damage as before.
        let shown = attempts.show().unwrap();
        fs::write(attempts.file(), "{}").unwrap();
        attempts.refused(shown);
        assert!(attempts.open().unwrap_err().message.contains("记录坏过"));
    }

    /// Only exactly what the version before wrote counts as no record.
    #[test]
    fn the_record_of_the_version_before_is_no_record() {
        let (_tmp, attempts) = lab();
        attempts.show().unwrap();
        let now = clock().unwrap();
        let earlier = json!({
            "format": 1, "failures": LIMIT, "boot": now.boot, "at": now.at,
            "id": uuid::Uuid::new_v4(),
        });
        let write = |record: &serde_json::Value| {
            fs::write(attempts.file(), record.to_string()).unwrap();
        };
        write(&earlier);
        attempts.open().unwrap();
        attempts.refused(attempts.show().unwrap());
        assert_eq!(count(&attempts), 1);
        for (field, value) in [
            ("format", json!(2)),
            ("id", json!("x")),
            ("failures", json!(-1)),
            ("more", json!(1)),
        ] {
            let mut other = earlier.clone();
            other[field] = value;
            write(&other);
            let e = attempts.open().unwrap_err();
            assert!(e.message.contains("记录坏过"), "{field}: {e}");
        }
        let mut short = earlier;
        short.as_object_mut().unwrap().remove("boot");
        write(&short);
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
                let details = e.details.unwrap();
                assert_eq!(details["reason"], "owner_count_unreadable", "{details}");
                assert_eq!(details["file"], FILE);
                assert!(details["next"].as_str().unwrap().contains(FILE));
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

    /// Every way the lock file can be wrong names the lock file, and none of them waits.
    #[cfg(unix)]
    #[test]
    fn a_lock_out_of_reach_says_so_at_once() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let (tmp, attempts) = lab();
        attempts.show().unwrap();
        let lock = attempts.paths.state().join("owner-checks.lock");
        let refused = |what: &str| {
            let start = std::time::Instant::now();
            for e in [attempts.open().unwrap_err(), attempts.show().err().unwrap()] {
                assert_eq!(e.code, "needs_local_confirmation");
                let details = e.details.unwrap();
                assert_eq!(
                    details["reason"], "owner_count_unreadable",
                    "{what}: {details}"
                );
                assert_eq!(details["file"], LOCK, "{what}");
                assert!(details["next"].as_str().unwrap().contains(LOCK));
            }
            assert!(start.elapsed() < TURN, "{what}");
            // Out of the way, as it says.
            fs::rename(&lock, tmp.path().join(what)).unwrap();
            attempts.open().unwrap();
            fs::remove_file(&lock).unwrap();
        };
        fs::set_permissions(&lock, fs::Permissions::from_mode(0)).unwrap();
        // Root opens everything.
        if fs::OpenOptions::new().write(true).open(&lock).is_err() {
            refused("closed");
        } else {
            fs::remove_file(&lock).unwrap();
        }
        fs::create_dir(&lock).unwrap();
        refused("directory");
        symlink(tmp.path().join("elsewhere"), &lock).unwrap();
        refused("link");
        let pipe = std::ffi::CString::new(lock.to_str().unwrap()).unwrap();
        // SAFETY: a path that ends in NUL.
        assert_eq!(unsafe { libc::mkfifo(pipe.as_ptr(), 0o600) }, 0);
        refused("pipe");
        // With somebody at the other end it opens, and is still no file.
        // SAFETY: as above.
        assert_eq!(unsafe { libc::mkfifo(pipe.as_ptr(), 0o600) }, 0);
        let reader = {
            use std::os::unix::fs::OpenOptionsExt;
            let mut options = fs::OpenOptions::new();
            options.read(true).custom_flags(libc::O_NONBLOCK);
            options.open(&lock).unwrap()
        };
        refused("pipe that is read");
        drop(reader);
    }

    #[test]
    fn a_lock_somebody_holds_is_in_use_and_nothing_is_broken() {
        use fs2::FileExt;
        let (_tmp, attempts) = lab();
        attempts.show().unwrap();
        let file = attempts.paths.state().join("owner-checks.lock");
        let held = fs::File::open(file).unwrap();
        held.lock_exclusive().unwrap();
        let e = attempts.open().unwrap_err();
        assert_eq!(e.code, "needs_local_confirmation");
        assert!(e.message.contains("占着"), "{e}");
        let details = e.details.unwrap();
        assert_eq!(details["reason"], "owner_count_busy");
        assert_eq!(details["file"], LOCK);
        FileExt::unlock(&held).unwrap();
        attempts.open().unwrap();
    }

    /// Whoever keeps the pause going is somebody to find, not somebody to let through.
    #[test]
    fn a_pause_says_what_to_do_when_somebody_else_asked() {
        let (_tmp, attempts) = lab();
        for _ in 0..LIMIT {
            attempts.refused(attempts.show().unwrap());
        }
        let next = attempts.open().unwrap_err().details.unwrap()["next"].clone();
        let next = next.as_str().unwrap();
        for part in ["停掉", "不要为了解除限制去通过它弹的框", FILE] {
            assert!(next.contains(part), "{next}");
        }
    }
}

//! Sync bookkeeping that is not part of the effective state (`state/effective/status.json`):
//! the last successful remote check, the persisted offline summary, the failure counter that
//! stops a plan failing twice in a row, after-the-fact notices of automatic applies and the
//! one-time `auto_apply` disclosure. Required local state, not a cache, but nothing here can
//! make content live: only the ledger and the native bytes written with it can.
use crate::{
    v2::contract::{limits::STATUS, paths::physical_path, Code, LocalPaths, TxLock},
    Result,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    fs,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
};

/// Offline for at least 7×24 hours, counted from the last successful remote check.
pub const OFFLINE_SECS: u64 = 7 * 24 * 3600;
/// More than 30 distinct logical entries changed at once.
pub const SUMMARY_ENTRIES: usize = 31;

pub fn dir(paths: &LocalPaths) -> PathBuf {
    paths.state().join("effective")
}

fn file(paths: &LocalPaths) -> PathBuf {
    dir(paths).join("status.json")
}

/// The summary shown before anything is applied after a long absence or a large batch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Summary {
    /// Seconds between the last successful remote check and this fetch.
    pub offline: u64,
    /// Distinct logical entries (`slot:id`) that differ from the live state.
    pub entries: Vec<String>,
    pub commit: String,
    pub at: u64,
}

impl Summary {
    /// `None` below both thresholds.
    pub fn check(
        last_check: Option<u64>,
        fetched_at: u64,
        entries: BTreeSet<String>,
        commit: &str,
    ) -> Option<Summary> {
        let offline = last_check.map_or(0, |t| fetched_at.saturating_sub(t));
        (offline >= OFFLINE_SECS || entries.len() >= SUMMARY_ENTRIES).then(|| Summary {
            offline,
            entries: entries.into_iter().collect(),
            commit: commit.to_owned(),
            at: fetched_at,
        })
    }
}

/// An automatic apply, kept until the user has seen it (notify afterwards).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Notice {
    pub record: String,
    pub at: u64,
    pub entries: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Failure {
    /// Digest of the plan that failed.
    pub plan: String,
    pub count: u32,
    /// The last time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop: Option<Stop>,
    /// The version that was to be at the place in `stop`. A later plan that brings the same
    /// there is the same change again, whatever else is new in it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wanted: Option<String>,
}

impl Failure {
    /// Where it stopped, when it was at a file.
    pub fn place(&self) -> Option<&Path> {
        self.stop.as_ref()?.path.as_deref()
    }

    /// `brings` is what `plan` brings to [`Self::place`].
    fn again(&self, plan: &str, brings: Option<&str>) -> bool {
        self.plan == plan || (brings.is_some() && self.wanted.as_deref() == brings)
    }
}

/// Where a switch stopped and what stopped it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stop {
    /// ID of the switch.
    pub switch: String,
    /// The first file that was not written any more; `None` when it was none of them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<PathBuf>,
    /// What the write answered; `None` when the program was ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cause: Option<Cause>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cause {
    pub code: String,
    pub message: String,
}

/// Source conflicts stop the entire batch before the effective round.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceStop {
    pub local: String,
    pub remote: String,
    pub stamp: String,
    pub conflicts: BTreeSet<String>,
    pub drafts: BTreeSet<String>,
}

/// A landing that waits as a whole because one of its places cannot be read or written.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Unreachable {
    pub target: String,
    pub agent: String,
    /// `~/…`
    pub path: String,
    /// What is wrong there and what helps, for the person.
    pub reason: String,
    /// The library waits for this place as well: links into it went away with the directory, or
    /// are behind what stands in its place now.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub library: bool,
}

/// What the last round could not write: anything at all, or some `landings` alone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LastError {
    /// Since when it is like this.
    pub at: u64,
    pub code: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<serde_json::Value>,
    #[serde(default)]
    pub landings: Vec<Unreachable>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Status {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<SourceStop>,
    /// A checked fetch can precede a source stop. Only a completed round
    /// advances last_remote_check, the offline-summary baseline.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fetched_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_remote_check: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<Summary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acknowledged: Option<Summary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<Failure>,
    /// Where the unfinished switch stopped, noted while its files still show it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop: Option<Stop>,
    #[serde(default)]
    pub notices: Vec<Notice>,
    /// The `auto_apply = "text"` default was disclosed to the user.
    #[serde(default)]
    pub disclosed: bool,
    /// Why the last round paused, until a round completes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paused: Option<String>,
    /// Gone with the first round that writes everywhere.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<LastError>,
}

/// A plan that failed this many times in a row is only tried again when a person asks for it.
pub const MAX_FAILURES: u32 = 2;

impl Status {
    pub fn load(paths: &LocalPaths) -> Result<Status> {
        match fs::symlink_metadata(dir(paths)) {
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => return Err(Code::Blocked.err("invalid sync status directory")),
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Status::default()),
            Err(e) => return Err(e.into()),
        }
        let path = file(paths);
        match fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_file() && meta.len() <= STATUS.most => {}
            Ok(meta) if meta.is_file() => return Err(STATUS.unreadable(&path, meta.len())),
            Ok(_) => return Err(Code::Blocked.err("sync status is not a regular file")),
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Status::default()),
            Err(e) => return Err(e.into()),
        }
        serde_json::from_slice(&fs::read(&path)?)
            .map_err(|_| Code::Blocked.err("sync status is damaged; nothing is applied"))
    }

    /// Same-directory temp file, fsync, rename (owner-only).
    pub fn save(&self, lock: &TxLock) -> Result<()> {
        let paths = lock.paths();
        let bytes = serde_json::to_vec(self)?;
        STATUS.room(&file(paths), bytes.len())?;
        let dir = dir(paths);
        lock.guard().verify(&dir)?;
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&dir)?;
        let tmp = dir.join(format!(".status-{}.tmp", uuid::Uuid::new_v4()));
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
        }
        let result = (|| {
            let mut f = options.open(&tmp)?;
            f.write_all(&bytes)?;
            f.sync_all()?;
            fs::rename(&tmp, file(paths))?;
            fs::File::open(&dir)?.sync_all()?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        result
    }

    /// Keep what the last round could not write; whether that says anything new.
    pub fn remember(&mut self, now: Option<LastError>) -> bool {
        let same = match (&self.last_error, &now) {
            (Some(old), Some(new)) => {
                let since = LastError {
                    at: old.at,
                    ..new.clone()
                };
                *old == since
            }
            (old, new) => old.is_none() && new.is_none(),
        };
        if !same {
            self.last_error = now;
        }
        !same
    }

    /// `plan` failed at [`Self::stop`], where it was to bring `wanted`.
    pub fn failed(&mut self, plan: &str, wanted: Option<String>) {
        let stop = self.stop.take();
        let at = stop.as_ref().and_then(|s| s.path.as_deref());
        let before = self.failure.take().filter(|f| {
            let same = f.place() == at;
            f.again(plan, wanted.as_deref().filter(|_| same))
        });
        self.failure = Some(Failure {
            plan: plan.to_owned(),
            count: before.map_or(0, |f| f.count).saturating_add(1),
            stop,
            wanted,
        });
    }

    pub fn succeeded(&mut self) {
        (self.failure, self.stop) = (None, None);
    }

    /// The same change already failed twice in a row; `brings` is what `plan` brings to the
    /// place of that failure.
    pub fn stopped(&self, plan: &str, brings: Option<&str>) -> bool {
        self.failure
            .as_ref()
            .is_some_and(|f| f.count >= MAX_FAILURES && f.again(plan, brings))
    }

    /// What everybody is told who needs the change that failed twice: which file, why, and that
    /// the person tries it again with a sync.
    pub fn refusal(&self, home: &Path) -> Option<crate::Error> {
        let failure = self.failure.as_ref().filter(|f| f.count >= MAX_FAILURES)?;
        let mut details = serde_json::json!({
            "reason": "failed_before",
            "count": failure.count,
            "next": "在 App 的「同步」页点「立即同步」，或者在终端运行 continuo sync：会先把上次没写完的收好，再试一次。后台、网页和 MCP 不会再试",
        });
        let stop = failure.stop.as_ref();
        let mut at = String::new();
        if let Some(path) = stop.and_then(|s| s.path.as_deref()) {
            let inside = [home, &physical_path(home)]
                .into_iter()
                .find_map(|home| path.strip_prefix(home).ok());
            let path = match inside {
                Some(rest) => format!("~/{}", rest.display()),
                None => path.display().to_string(),
            };
            at = format!("停在 {path}，");
            details["path"] = path.into();
        }
        let why = match stop.map(|s| &s.cause) {
            Some(Some(cause)) => {
                details["cause"] = serde_json::json!(cause);
                format!("原因：{}", cause.message)
            }
            Some(None) => "写到一半程序被关掉了".to_owned(),
            None => "原因没有记下来".to_owned(),
        };
        let count = failure.count;
        let message = format!("同一处改动连续 {count} 次没有写成，已经退回原样：{at}{why}");
        Some(Code::Blocked.err(message).details(details))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(n: usize) -> BTreeSet<String> {
        (0..n).map(|i| format!("always:n{i}")).collect()
    }

    #[test]
    fn offline_summary_thresholds() {
        let day = 24 * 3600;
        // Exactly 7×24 h triggers; one second less does not.
        assert!(Summary::check(Some(0), 7 * day, keys(1), "c").is_some());
        assert!(Summary::check(Some(1), 7 * day, keys(1), "c").is_none());
        assert!(Summary::check(Some(0), 8 * day, keys(0), "c").is_some());
        // 30 entries do not trigger, 31 do.
        assert!(Summary::check(Some(0), 60, keys(30), "c").is_none());
        let s = Summary::check(Some(0), 60, keys(31), "c").unwrap();
        assert_eq!(s.entries.len(), 31);
        // Never checked: no offline time to count.
        assert!(Summary::check(None, 99 * day, keys(2), "c").is_none());
    }

    #[test]
    fn same_plan_twice_stops() {
        let mut s = Status::default();
        s.failed("p", None);
        assert!(!s.stopped("p", None));
        s.failed("q", None);
        s.failed("p", None);
        assert!(
            !s.stopped("p", None),
            "a different plan in between resets the count"
        );
        s.failed("p", None);
        assert!(s.stopped("p", None));
        assert!(!s.stopped("q", None));
    }

    #[test]
    fn the_same_file_in_another_plan_is_the_same_change() {
        let fails = |s: &mut Status, plan: &str, path: &str, wanted: &str| {
            s.stop = Some(Stop {
                switch: plan.to_owned(),
                path: Some(path.into()),
                cause: None,
            });
            s.failed(plan, Some(wanted.to_owned()));
        };
        let mut s = Status::default();
        fails(&mut s, "p", "/a", "1");
        fails(&mut s, "q", "/a", "1");
        assert!(s.stopped("r", Some("1")));
        assert!(!s.stopped("r", Some("2")), "something else is to be there");
        assert!(!s.stopped("r", None), "this plan leaves the file alone");
        fails(&mut s, "r", "/a", "2");
        assert!(!s.stopped("r", Some("2")));
        fails(&mut s, "s", "/b", "2");
        assert!(!s.stopped("s", Some("2")), "another file");
    }

    #[test]
    fn an_error_that_stays_the_same_keeps_its_time() {
        let error = |at: u64, message: &str| {
            Some(LastError {
                at,
                code: "blocked".into(),
                message: message.into(),
                details: None,
                landings: Vec::new(),
            })
        };
        let mut s = Status::default();
        assert!(!s.remember(None));
        assert!(s.remember(error(1, "a")));
        assert!(!s.remember(error(2, "a")));
        assert_eq!(s.last_error, error(1, "a"));
        assert!(s.remember(error(3, "b")));
        assert_eq!(s.last_error, error(3, "b"));
        assert!(s.remember(None));
        assert_eq!(s.last_error, None);
    }
}

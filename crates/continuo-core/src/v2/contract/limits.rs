//! Files of this machine's own state that are read only up to a size. A write that would go past
//! it is refused before the first byte, or the file could be written once and never read again.
//!
//! The journal, the receipts with their copies and the switch record have no such limit.
use super::{Code, FileChange, LocalPaths, NodeState};
use crate::Result;
use std::path::Path;

pub(crate) struct Limit {
    /// Bytes that are still read.
    pub most: u64,
    /// The file, for the person.
    pub what: &'static str,
    /// What helps when it would get too large.
    pub next: &'static str,
    /// What helps when it is too large already.
    pub unread: &'static str,
}

const MB: u64 = 1024 * 1024;
const PLAIN: &str = "把里面用不到的内容去掉再试";
const KEEP: &str = "文件没有坏，先不要删，也不要改";

/// `local.toml` and the other small files of settings and bookkeeping.
pub(crate) const SETTINGS: Limit = Limit {
    most: 64 * 1024,
    what: "本机设置文件",
    next: PLAIN,
    unread: PLAIN,
};
/// `state/import/pending.toml`: some 150 bytes for every file an import takes in.
pub(crate) const IMPORT: Limit = Limit {
    most: 16 * MB,
    what: "导入的进度记录",
    next: "这次少选一些内容，分几次导入",
    unread: KEEP,
};
/// Notes and connections of every landing as they are, and before and after every apply on record.
pub(crate) const LEDGER: Limit = Limit {
    most: 32 * MB,
    what: "生效账本",
    next: "这台电脑先不再写入新内容，已经写好的照常用，没写进去的也不会丢。\
           账本里留着每次应用前后的全文，不在最近 50 次里的记录满 30 天以后，下一轮同步会清掉它们，再把没写进去的写好",
    unread: KEEP,
};
/// One file under `state/texts/`.
pub(crate) const TEXT: Limit = Limit {
    most: 64 * MB,
    what: "一份正文的留底",
    next: "把这份内容分成几份，或者去掉用不到的部分再试",
    unread: KEEP,
};
pub(crate) const GRANTS: Limit = Limit {
    most: crate::v2::secrets::MAX as u64,
    what: "密钥放行记录",
    next: "先收回用不到的放行再试",
    unread: KEEP,
};
pub(crate) const STATUS: Limit = Limit {
    most: 4 * MB,
    what: "同步记录",
    next: "先把自动写入的通知标为已看再试",
    unread: "里面只有上次检查的时间、通知和上次停下的原因；把它移走，再同步一次",
};
pub(crate) const TAKEOVER: Limit = Limit {
    most: 16 * MB,
    what: "接管记录",
    next: PLAIN,
    unread: KEEP,
};
pub(crate) const TAKEOVER_BACKUP: Limit = Limit {
    most: 64 * MB,
    what: "接管前的留底",
    next: "接管要改的文件太大；把 agent 目录里用不到的大文件移走，重新预览再接管",
    unread: KEEP,
};

fn size(bytes: u64) -> String {
    match bytes {
        0..=1_048_575 => format!("{} KB", bytes.div_ceil(1024)),
        _ => format!("{:.1} MB", bytes as f64 / MB as f64),
    }
}

impl Limit {
    fn error(&self, path: &Path, bytes: u64, message: String, next: &str) -> crate::Error {
        Code::TooLarge.err(message).details(serde_json::json!({
            "path": path, "size": bytes, "most": self.most, "next": next,
        }))
    }

    /// Whether `bytes` may be written to `path`. Nothing is written when they may not.
    pub fn room(&self, path: &Path, bytes: usize) -> Result<()> {
        let bytes = bytes as u64;
        if bytes <= self.most {
            return Ok(());
        }
        let (what, now, most) = (self.what, size(bytes), size(self.most));
        let message = format!("{what}会有 {now}，超过 {most} 的上限就读不回来了，所以什么都没有写");
        Err(self.error(path, bytes, message, self.next))
    }

    /// The file at `path` is too large to read. Not one that was written since [`Self::room`].
    pub fn unreadable(&self, path: &Path, bytes: u64) -> crate::Error {
        let (what, now, most) = (self.what, size(bytes), size(self.most));
        let message = format!("{what}有 {now}，超过 {most} 的上限，没有读它，也什么都没有写");
        self.error(path, bytes, message, self.unread)
    }

    /// One that is too large already may still get smaller.
    pub fn change(&self, change: &FileChange) -> Result<()> {
        let len = |node: &Option<NodeState>| match node {
            Some(NodeState::File { content, .. }) => content.len(),
            _ => 0,
        };
        let after = len(&change.after);
        if after <= len(&change.before) {
            return Ok(());
        }
        self.room(&change.path, after)
    }
}

/// Every file with a limit that goes through the writer.
pub(crate) fn check(paths: &LocalPaths, change: &FileChange) -> Result<()> {
    let config = paths.config_dir();
    let limit = if change.path == crate::v2::effective::ledger_path(paths) {
        &LEDGER
    } else if change.path == config.join("grants.json") {
        &GRANTS
    } else if change.path == paths.local_toml() {
        &SETTINGS
    } else {
        return Ok(());
    };
    limit.change(change)
}

#[cfg(test)]
mod tests {
    #![cfg(unix)]
    use super::*;
    use crate::v2::{
        contract::{paths, LegacyDirs, PathGuard, TxLock},
        effective::status::{Notice, Status},
        takeover::{store, TakeoverState},
    };
    use std::{collections::BTreeSet, fs};

    /// Written files are read back; one that could not be is refused and the one before stays.
    #[test]
    fn every_state_file_is_refused_before_it_is_too_large_to_read() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap();
        let at = LocalPaths::for_home(&home);
        let guard = PathGuard::new(home.clone(), LegacyDirs::new(&home, None)).unwrap();
        let lock = TxLock::acquire(&guard, &at).unwrap();
        let refused = |result: Result<()>, what: &str| {
            let e = result.unwrap_err();
            assert!(Code::TooLarge.is(&e), "{e:?}");
            assert!(e.message.starts_with(what), "{}", e.message);
            assert!(!e.details.unwrap()["next"].as_str().unwrap().is_empty());
        };
        let bytes = |n: u64| "x".repeat(n as usize);

        let settings = at.local_toml();
        let write = |n| paths::write_private(&guard, &settings, &bytes(n), ".tmp-", &SETTINGS);
        let read = || paths::read_private(&guard, &settings, &SETTINGS);
        write(SETTINGS.most).unwrap();
        refused(write(SETTINGS.most + 1), SETTINGS.what);
        assert_eq!(read().unwrap(), Some(bytes(SETTINGS.most)));
        fs::write(&settings, bytes(SETTINGS.most + 1)).unwrap();
        refused(read().map(|_| ()), "本机设置文件有 65 KB");

        let mut status = Status::default();
        status.notices.push(Notice {
            record: "first".into(),
            at: 1,
            entries: vec![],
        });
        status.save(&lock).unwrap();
        let mut more = status.clone();
        more.notices[0].record = bytes(STATUS.most);
        refused(more.save(&lock), STATUS.what);
        assert_eq!(Status::load(&at).unwrap(), status);
        let file = crate::v2::effective::status::dir(&at).join("status.json");
        fs::write(&file, bytes(STATUS.most + 1)).unwrap();
        refused(Status::load(&at).map(|_| ()), "同步记录有 4.0 MB");

        let mut state = TakeoverState {
            catch_up: true,
            ..Default::default()
        };
        store::save_state(&lock, &state).unwrap();
        state.paused_targets = BTreeSet::from([bytes(TAKEOVER.most)]);
        refused(store::save_state(&lock, &state), TAKEOVER.what);
        assert!(store::load_state(&at).unwrap().paused_targets.is_empty());
        fs::write(
            at.takeover_state().join("state.json"),
            bytes(TAKEOVER.most + 1),
        )
        .unwrap();
        refused(store::load_state(&at).map(|_| ()), "接管记录有 16.0 MB");
    }
}
